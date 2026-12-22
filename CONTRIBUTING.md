# Contributing

Thanks for helping. Before you open a pull request:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
shellcheck -s sh install.sh scripts/*.sh android/build.sh    # when you touched a script
```

<<<<<<< HEAD
`parachute doctor` and `parachute demo` check a desktop without a model; run them after changes to the Linux platform. `scripts/eval.sh` runs 31 everyday tasks with a real model and checks each result independently of the agent; run it before and after changes to the core, a platform layer, the prompt or an app map (`docs/eval.md`). Releases: `docs/releasing.md`.
=======
When you add or change a setting in `crates/parachute-config/src/schema.rs`, run `scripts/gen-config-docs.sh` and copy the same tables into `docs/configure-with-an-agent.md`; a test fails while either is stale. User docs are in `docs/` (index: `docs/README.md`): keep commands and their output real.

`parachute doctor` and `parachute demo` check a desktop without a model; run them after changes to the Linux platform. Releases: `docs/releasing.md`.
>>>>>>> main

## Where things go

- Anything every platform needs (the program language, runtime, agent loop, prompts, policy) goes in `crates/parachute-core`. It must not depend on an operating system API.
- Platform code goes in its own crate (`parachute-linux`, `parachute-android`) and implements the core's `Platform` trait.
- App hints go in `crates/parachute-core/maps/<app-id>.json`.

## Rules

- Act on accessibility nodes, not screen coordinates.
- Every step the agent takes must be checkable against a fresh read of the screen.
- Risky actions (buy, pay, send, call, delete, system-changing shell commands) must go through the policy in `parachute-core/src/agent/policy.rs`.
- Code copied from another project needs a compatible licence (MIT, Apache-2.0, BSD), an SPDX header and origin line in the file, and an entry in `NOTICE`. No GPL or AGPL code.

Commits are squashed on merge. Use a short imperative subject line.
