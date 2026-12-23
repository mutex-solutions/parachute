# Contract UI v1

One JSON document describes a finite task. The host validates the entire document, approves the goal and permitted effects, then runs locally until the goal passes or execution pauses. There is no model callback on the success path. A valid program is not permission to execute it. This crate implements the interpreter and a deterministic mock, not an authorization policy, model client or desktop driver.

How the agent loop uses this language (prompt, segments, streaming, done-checks) is described in [How Parachute works](https://mutex.solutions/docs/parachute/concepts/how-it-works/).

## What the agent added to v1

The sections below describe the first contract. The interpreter in `src/language.rs`, `src/model.rs` and `src/runtime.rs` has since grown these additions, which real apps needed. Where a sentence below disagrees with this list, this list and the code are right.

| Addition | Meaning | Code |
|---|---|---|
| `{"type":{"window":W,"text":"..."}}` | Type text with the keyboard into the focused control. The text is redacted in failure reports. | `language.rs` `Step::Type` |
| `{"switch":"Chromium"}` | Bring an open window or app to the front. | `Step::Switch` |
| `{"shell":"ls"}` | Run a command line in the agent's own terminal session (Linux). | `Step::Shell` |
| `{"output":"text"}` predicate | The agent terminal's recent output contains the text. Unknown when the platform has no terminal. | `Predicate::Output` |
| `name_contains` in `Q` | Case-insensitive substring of the name, for waiting on content not seen yet. `Q` needs `role`, `name` or `name_contains`. | `Query`, `model.rs` `Node::matches` |
| `…` suffix | A `name` or `value` ending in `…` or `...` after at least 8 characters matches by prefix, because the view cuts long names. | `model.rs` `same_text` |
| Window = title or app | `window` in steps and predicates matches the foreground title or the app id, ignoring ASCII case. | `model.rs` `Ui::in_window` |
| Long texts | The text of `type`, `set_value` and `shell` may hold 8,192 characters. Other strings keep the limit of 1,024 bytes. | `language.rs` `shape` |
| Readable text | Special spaces equal a plain space and invisible marks are ignored in names, values and window titles; a run of white space in a name or title equals one space. | `model.rs` `readable` |
| Whole name first | In a target, a node whose whole name is the given text wins over longer names that a trailing `…` also matches. | `runtime.rs` |
| `nth` in predicates | `exists` needs that many matches; `focus` needs the focus on that match. | `Predicate::observe` |
| `"state":"disabled"` | Matches a node without the state `enabled`. | `Node::matches` |
| Late reads | A match first read after a wait's deadline is a `timeout`; the read at entry always counts. | `Session::wait` |
| Streamed parts | The agent validates and runs one top-level step at a time (`Step::parse_one`, `Session::part`), then the goal. Each part is its own session, so the 120 s clock, the 4,096-attempt budget and the patch budget are per part. | `runtime.rs`, `agent/segment.rs` |

The agent loop does not use the repair protocol (`probe`, `find`, `Patch`) yet: after a failure it shows the model the failure report and a fresh view, and asks for a new program.

## Wire language

```json
{
  "version": 1,
  "steps": [
    {"open":"demo:editor"},
    {"wait_until":{"test":{"window":"Editor"},"timeout_ms":500}},
    {"if":{"test":{"not":{"file":"out.pdf"}},"then":[
      {"call":"export_pdf"},
      {"wait_until":{"test":{"file":"out.pdf"},"timeout_ms":1000,"stable_ms":20}}
    ]}}
  ],
  "goal": {"all":[{"window":"Editor"},{"file":"out.pdf"}]}
}
```

This task ensures existence, not freshness. For an export that must be new, reserve a fresh destination or assert absence **before** export and use an independent identity/content check where possible. [The runnable example](examples/export.json) waits for either success or a known late dialog before branching.

Objects are closed. No duplicate or unknown fields, nulls, positional records, comments, expressions, interpolation, sleep, recursion or implicit retry. Step and predicate objects have exactly one operator. Names, paths, titles and chords are nonblank strings. `value` and `set_value` may be empty; the text of `type` may be white space, not empty. Strings are exact, case-sensitive, at most 1,024 UTF-8 bytes, no NUL. JSON input ≤65,536 bytes; depth ≤40 edges from root. Validation precedes effects, including validation of dead branches. Invalid documents return a parse/validation string, not a runtime failure.

### State and predicates

A snapshot is the foreground window title (or none), ordered live nodes of that window, focused node ID (or none), a UI availability bit and an independent set of existing file paths. A node has a generation-specific ID, role, accessible name, string value and set of state labels. IDs are unique within a snapshot and must not be reused for a replacement. Programs never see or address IDs. The mock trusts fixture authors to maintain these invariants.

`Q` is a nonempty object of string filters `role`, `name`, `value`, `state`; at least role or name is required. All supplied filters must match **the same node**. State is membership, e.g. `{"role":"input","name":"Title","state":"editable","value":""}`. No substring matches, fuzzy fallbacks or positional selection.

| Predicate `P` (metavariables unquoted) | Meaning |
|---|---|
| `{"exists":Q}` | At least one match; not a uniqueness check. |
| `{"focus":Q}` | The foreground focused node matches Q. |
| `{"window":"Editor"}` | Foreground title equals the literal. |
| `{"file":"out.pdf"}` | Exact membership in the file set; no OS reads or path expansion. |
| `{"not":P}` | Negation. |
| `{"all":[P,…]}`, `{"any":[P,…]}` | Conjunction/disjunction of 1–16 operands. |

Predicate depth ≤8 counting the outer operator as 1. Each evaluation uses one snapshot. Results are `true`, `false`, `unknown` (serialized as strings in reports). Unavailable UI makes UI leaves unknown, not absent; files remain observable. Negation preserves unknown. False dominates `all`, true dominates `any`; otherwise an unknown operand makes the result unknown. A known empty snapshot is distinct from unavailable. This version does not model partially missing attributes.

### Instructions

`S` denotes an array of steps. Top-level `steps` may be empty. At most 256 source instructions summed over all blocks, block depth ≤8 including the top-level block. The runtime appends `assert(goal)` and only returns success after it passes. The host should pin an independently checked task goal before execution, not trust a model's convenient success criterion.

| Step | Behavior |
|---|---|
| `{"act":{"window":"Editor","target":Q,"action":A}}` | Require this title, exactly one fresh match and state `enabled`. A target may carry `"nth": N` (from 1, view order) to pick one of several identical matches; without it more than one match is `ambiguous`. `A` is `"click"`, `"long_click"` (press and hold; touch platforms only), `"focus"` or `{"set_value":"new text"}`. Setting replaces, never appends; mock requires `editable`. |
| `{"key":{"window":"Editor","chord":"Ctrl+S"}}` | One opaque key/chord scoped to this foreground title. Check focus separately when needed. |
| `{"open":"demo:editor"}` | Dispatch an opaque resource identifier; not a shell command. |
| `{"call":"export_pdf"}` | One named, zero-argument host skill. Mock denies names not in `Mock.skills`. No nested DSL execution. |
| `{"assert":P}` | Sample once. False fails `assertion`, unknown fails `unknown`. |
| `{"wait_until":{"test":P,"timeout_ms":500,"stable_ms":15}}` | Observe immediately, then wait as below. `stable_ms` defaults to 0. |
| `{"if":{"test":P,"then":S,"else":S}}` | Sample once; execute only the selected block. `else` defaults to `[]`. Unknown pauses, never selects `else`. |
| `{"while":{"test":P,"max":3,"body":S}}` | Pre-test. False exits, unknown pauses. Run nonempty body at most `max` times (integer 1–100). If still true at the next test, fail `loop_limit`; don't silently succeed. |

Effects are resolved at instruction time, not cached across waits. A backend must recheck scope and live generation at dispatch. `stale` and `denied` guarantee no delivery; ambiguous delivery is `indeterminate`, never auto-replayed. Acknowledgment means dispatch, **not** task success. Neither a successful action nor a quiet event stream implies readiness. For a real adapter, bind titles to an authenticated app/window identity, revalidate selectors/permissions atomically where available and fail closed otherwise.

### Wait, quiescence and budgets

All times are integer monotonic milliseconds. `1 ≤ timeout_ms ≤ 60000`, `0 ≤ stable_ms ≤ timeout_ms`. No implicit stability period. Each attempt has a fixed deadline `min(entry + timeout_ms, session_start + 120000)`. Noise, observed progress and missed events cannot extend it.

1. Read a fresh snapshot at entry and at every wake, including the deadline. Evaluate all leaves in order. Evidence is the vector of `(leaf truth, first matching generation or none)`. Only `exists` and `focus` supply generation IDs.
2. A wait passes when the predicate is true and the same true evidence has been observed for at least `stable_ms` since its first sample. False, unknown or changed evidence restarts the interval. A replacement button or a switch between disjuncts restarts it even if the root stays true. Unrelated events and changes to unqueried values do not. Additional matches after the first do not change the witness; `act` still checks uniqueness.
3. If not satisfied at the deadline, fail `timeout` (or `budget` if the session cap shortened the wait). Otherwise wake on the first notification, next 25 ms reconciliation poll, stability maturity if applicable, or deadline, whichever comes first. A non-progressing or overshooting `advance` fails `clock`. A match that matures exactly at the deadline wins.

This is **sampled** quiescence, not proof of continuous truth. A silent pulse shorter than a poll can disappear; even a silent false→true excursion between samples can be invisible. Use durable end states, not transient toasts. Polling bounds detection lag for persistent changes in this mock; it is not a sleep instruction.

The session has 4,096 attempted instructions including failed attempts, loop headers, patch instructions and the final goal. Wait rechecks count as guards, not new instructions. All attempts share the same inclusive 120 s clock budget and at most three accepted patches. These are semantic execution bounds, not CPU/memory or network watchdogs. In the mock only waits advance time; a production host must separately bound blocking backend work and repair latency.

## Failure and repair protocol

`Session::run` stops **before advancing the failed instruction**, freezes the continuation and returns `Err(&Failure)`. Repeated `run` while paused returns the same failure. Repeated `run` after success returns the same stats. Example from `cargo run --example export`:

```json
{
  "failure":1, "path":"/steps/4/then/0",
  "clause":{"act":{"window":"Export options","target":{"role":"button","name":"Continue"},"action":"click"}},
  "reason":{"dispatch":"stale"}, "observed":null,
  "at_ms":175, "elapsed_ms":0,
  "stats":{"steps":6,"guards":14,"acknowledged":2,"patches":0},
  "repairable":true
}
```

`failure` is a one-based sequence number **within this session**. Transport must bind it to the correct session; the number is not a credential. Diagnostic paths use zero-based instruction indices, `/goal` for the terminal assertion, branch/block labels and `#N` for an active loop's count of entered bodies. Paths aren't patch selectors. `clause` omits control bodies and redacts `set_value` payloads; predicate literals, targets and other program strings can still be sensitive. `observed` is the last root verdict of this instruction or null if none. `at_ms` is backend time and `elapsed_ms` is this attempt's duration. Stats count attempts, root guard evaluations, acknowledged effects and accepted patches. They do not include model pulls.

Reasons: `assertion`, `unknown`, `timeout`, `wrong_window`, `missing`, `ambiguous`, `disabled`, `{"dispatch":"stale"}`, `{"dispatch":"denied"}`, `{"dispatch":"indeterminate"}`, `loop_limit`, `budget`, `clock`. Indeterminate effects, loop exhaustion, budget/clock failures and exhausted patch or instruction quotas are terminal. The host must stop and reconcile uncertain delivery independently, not guess that a retry is safe.

**Model boundary:** send only this report in the existing task context. No automatic screen, tree, log, neighbor dump or node values. While paused, allow at most eight valid read-only pulls total per failure:

- `probe(P)` → one truth value, for example `probe({"window":"Export options"})`.
- `find(Q)` → first three foreground matches, each `{role,name,enabled,focused}`; strings truncated to 32/64 Unicode scalar values respectively. No IDs or values. Unavailable UI returns an error. A truncated result is not a uniqueness proof.

The Rust methods take JSON strings. The host must limit the snapshot and paths to authorized task data, filter sensitive literals/names and treat UI strings as untrusted data. Do not expose the host's `backend()` accessor to the model. The mock scope is the current foreground and fixture file set, not a security boundary.

**Patch:** the model may stop or return one object such as:

```json
{"failure":1,"steps":[
  {"wait_until":{"test":{"exists":{"role":"button","name":"Continue"}},"timeout_ms":100}}
]}
```

`Patch::parse` applies the same grammar with at most 32 source instructions. After host approval, `session.patch(&patch)` requires a current, repairable, matching failure. A rejected patch leaves the pause intact. Call `run()` again. By default run the inserted steps **then retry that occurrence** with fresh reads and a new local timeout; `[]` is an explicit retry. Optional `"replace_action":true` instead substitutes a nonempty block for one definitely undelivered `act`, `key`, `open` or `call`. It cannot replace assertions, waits, control flow or the goal. If the guard itself is wrong and cannot be satisfied safely, abort and request a newly approved contract.

The runtime preserves the parent branch, loop iteration, remaining suffix and shared budgets. A failure inside a patch pauses there; later repairs resume the nested continuation. Future loop iterations still use the original body. There is no rollback, mutation of completed steps or automatic replay of the prefix. The model could explicitly duplicate effects in a new patch; an approving host still needs effect policy and idempotency checks. Program and patches are borrowed and must outlive the session. No persisted continuation across process crashes.

## Scripted backend

See `src/mock.rs` and `examples/export.rs`. `Mock::new(Ui, Vec<Event>)` stable-sorts by absolute timestamp, applies time-zero changes immediately and batches ties in input order before sampling. `Event::at` notifies; `Event::silent` changes underlying state without waking. `Noise` wakes without change. `Window` clears foreground nodes and focus. `Put` inserts or updates by generation; `Remove` clears matching focus. `Focus`, `File` and `Unavailable` update their stated domains. `InvalidateOnAct` removes a generation between resolution and the next node dispatch. `LoseNextAck` records the next delivered effect but reports indeterminate delivery.

The log is timestamped. `focus` and `set_value` update state synchronously; clicks, keys, opens and skills log only. Asynchronous results are supplied by the tape, **not causally generated** by actions. Tests should assert both the log and the outcome. No GUI, filesystem, model, IPC or network is touched by execution.
