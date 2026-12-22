# Parachute documentation

For Parachute 0.3.0. New here? Start with the [README](../README.md).

## Start here

| I want to... | Read |
|---|---|
| Use Parachute on Omarchy or another Linux desktop | [Getting started on Omarchy](getting-started-omarchy.md) |
| Use Parachute on my phone | [Getting started on Android](getting-started-android.md) |
| Find a quick answer | [FAQ](faq.md) |

## Reference

| Page | What is in it |
|---|---|
| [Configuration reference](configuration.md) | The settings files, the `parachute config` commands, and every key with type, default and meaning. Generated from the code. |
| [Talk to Parachute on Omarchy](omarchy.md) | Every `parachute listen` option, sessions, the bar item, key bindings by hand. |
| [Turn detection and plan check](voice-turns.md) | How Parachute decides you have finished talking, and how the plan check works. |
| [The overlay](overlay.md) | The pill, the screen-edge glow and the action marks on Hyprland. |
| [Use Parachute from other agents](mcp.md) | The MCP server and its tools. |

## For AI agents

Parachute is made to be set up and used by coding agents (Claude Code, Codex and others).

| Page | What is in it |
|---|---|
| [Configure Parachute with an agent](configure-with-an-agent.md) | A copy-paste prompt for your agent, the steps it should follow, recipes, every key, and how to verify. Say "set up Parachute for me" and point the agent here. |
| [llms.txt](../llms.txt) | The short index for agents: what Parachute is, where the docs are, which commands are safe to run. |
| [Use Parachute from other agents](mcp.md) | Let your agent read the screen and act through Parachute. |

## How it works, and contributing

| Page | What is in it |
|---|---|
| [How it works](how-it-works.md) | The core harness in detail: the view, the program language, the agent loop, safety, done-checking, speed. |
| [Measuring real tasks](eval.md) | `scripts/eval.sh`: 31 everyday tasks on Omarchy and Android with a real model, each checked independently of the agent. |
| [Contributing](../CONTRIBUTING.md) | Where code goes, the rules, the checks to run. |
| [Releasing](releasing.md) | How releases are built, signed and published. |
| [Security](../SECURITY.md) | How to report a problem, and what counts as a security bug. |

## Commands at a glance

```sh
parachute doctor                 # check this desktop; no model needed
parachute demo                   # self-test with fixed programs; no model needed
parachute overlay --demo         # the pill in every state; no model needed
parachute run "task"             # do one task (add --ui for the pill, --plan for the plan check)
parachute listen                 # talk to it from a terminal
parachute assistant toggle       # open or close the assistant (the pill)
parachute stop                   # stop the work in progress
parachute settings               # the Settings window
parachute config show            # the settings in use
parachute setup bindings         # the Hyprland keys
parachute setup bar              # the bar item
parachute windows                # the windows Parachute can see
parachute tree                   # the focused window, as the model sees it
parachute terminal               # watch the agent's own terminal
parachute mcp                    # serve Parachute to other agents
```

Every command has `--help`.
