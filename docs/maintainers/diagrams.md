# Diagrams of the core

The words that go with these drawings are in [How Parachute works](https://mutex.solutions/docs/parachute/concepts/how-it-works/).
Paths starting with `core/`, `agent/`, `view/` or `maps/` are under `crates/parachute-core/`.

## One task, from the request to the done-check

```mermaid
sequenceDiagram
    actor User
    participant Front as Front end (CLI, voice, MCP, Android app)
    participant Agent as Agent loop (core/agent/mod.rs)
    participant Plat as Platform (Linux or Android)
    participant Model as Planner model
    participant Check as Checkers (Jev, then a model)

    User->>Front: task, spoken or typed
    Front->>Agent: run_task(task)
    Agent-)Model: prewarm: open connections
    Agent-)Check: prewarm: open connections
    loop at most 12 turns
        Agent->>Plat: refresh + snapshot
        Plat-->>Agent: tree, rendered as the VIEW
        Agent->>Model: system prompt + TASK, APP MAP, HISTORY, VIEW (streamed)
        loop each step that completes in the stream
            Model-->>Agent: one step
            Agent->>Plat: fresh read, resolve the target
            opt the step is risky
                Agent->>User: approve?
                User-->>Agent: yes or no
            end
            Agent->>Plat: dispatch the effect
        end
        Model-->>Agent: goal, finishes_task
        Agent->>Plat: fresh read, assert the goal
        opt goal held, finishes_task false
            Agent-)Check: early check (Jev), while the next turn plans
        end
    end
    Agent->>Plat: fresh read
    Agent->>Check: is the task done?
    Check-->>Agent: Confirmed, Contradicted or Uncertain
    Agent-->>Front: Outcome (ok, end, summary, timing)
    Front-->>User: printed and spoken result
```

## The parts

```mermaid
flowchart TB
    subgraph fronts["Front ends"]
        cli["parachute run / do / tree<br/>crates/parachute/src/main.rs"]
        listen["parachute listen<br/>crates/parachute/src/listen.rs"]
        mcp["parachute mcp<br/>crates/parachute/src/mcp.rs"]
        app["Android app<br/>android/ (Kotlin)"]
    end
    subgraph core["parachute-core (no OS code)"]
        loop["Agent loop<br/>agent/mod.rs, segment.rs"]
        prompt["Prompt and app maps<br/>agent/prompt.rs, maps.rs, maps/*.json"]
        models["Model clients, streaming<br/>agent/model.rs, sse.rs, partial.rs"]
        policy["Safety policy<br/>agent/policy.rs"]
        decider["Done-checkers<br/>agent/decider.rs"]
        runtime["Language and runtime<br/>language.rs, runtime.rs, model.rs"]
        view["View rendering<br/>view/mod.rs, view/budget.rs"]
    end
    subgraph plats["Platforms (implement Backend + Platform)"]
        linux["parachute-linux<br/>AT-SPI, Hyprland IPC, uinput, tmux"]
        android["parachute-android<br/>ADB socket or JNI"]
    end
    voice["parachute-voice<br/>mic, VAD, STT, TTS"]
    kotlin["Accessibility service<br/>AndroidHost.kt"]

    cli --> loop
    mcp --> loop
    listen --> voice
    listen --> loop
    app -- "JNI: Core.nativeRun" --> android
    android --> loop
    loop --> prompt
    loop --> models
    loop --> decider
    loop --> policy
    loop --> view
    policy --> runtime
    runtime --> linux
    runtime --> android
    android -- "host.call(method, args)" --> kotlin
```
