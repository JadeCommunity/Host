# Recordings of Claude Code

Each file is a session of Claude Code 2.1.332 in stream-json (`claude -p --output-format stream-json --input-format stream-json`), recorded on 2026-12-17 with `--model haiku`, the cheapest model that Claude Code offers, and short prompts. `cancelled-while-asking.jsonl`, `cancelled-while-running.jsonl`, `two-step-plan.jsonl` and `resumed-plan.jsonl` are sessions of Claude Code 2.1.339, recorded the same way on 2026-12-18. The tests in `src/tests/` replay them through the driver and compare the actions it returns with the `actions` member of each line. The test in `crates/jade/src/default_plugins/claude_code.rs` replays them again through the built component and the plugin host.

| File | What it holds |
|---|---|
| `reply-with-tool.jsonl` | Streamed text, a `Bash` call that needs no permission and its result, usage, and the end of the turn. |
| `permission-allowed.jsonl` | A command that needs permission, and the person allowing it. |
| `permission-refused.jsonl` | The same command, with the person refusing it. |
| `question.jsonl` | `AskUserQuestion` with two options, and the person picking one. |
| `edits-and-plan.jsonl` | `TaskCreate` and `TaskUpdate`, a `Write` and an `Edit`, which become a plan and two diffs. |
| `cancelled.jsonl` | A turn that the person cancels while the text streams. |
| `cancelled-while-asking.jsonl` | A turn that the person cancels while a command waits for permission. Claude Code withdraws the request with `control_cancel_request`, ends the turn, and answers the next prompt. |
| `cancelled-while-running.jsonl` | A turn that the person cancels while an allowed command runs. Claude Code stops the command, reports it with `task_notification`, ends the turn, and answers the next prompt. |
| `not-signed-in.jsonl` | A configuration folder that is empty. Claude Code answers every prompt with `Not logged in`. |
| `settings-and-title.jsonl` | A change of the permission mode, a change of the model, and a session renamed with `/rename`. |
| `resumed.jsonl` | A session started with `--resume`. |
| `two-step-plan.jsonl` | A task of two steps. Claude Code loads its task tools with `ToolSearch`, then adds both tasks with `TaskCreate` and marks each one in progress and then completed with `TaskUpdate`. The plan ends with both steps completed. |
| `resumed-plan.jsonl` | A session resumed with `--resume` whose plan has two tasks, the first one completed. Claude Code marks task 2 completed with `TaskUpdate`, without listing its tasks first. The plan ends with both steps completed. |
| `effort.jsonl` | A session of Claude Code 2.1.339, recorded on 2026-12-18 with no prompt. Claude Code answers `get_settings` with the effort that applies, `medium`, and the person changes it to `low` with `apply_flag_settings` (T-0079). |

A session that starts without an effort that the person picked asks Claude Code for its settings with `get_settings`, under the request `jade-settings`. The driver started to ask after the other sessions were recorded, so their `start` events write the request and no answer to it follows.

`models.jsonl` is not a session. It is the run that lists the models of Claude Code 2.1.339 before any session exists (T-0078), with the effort that each one starts on when the person picks none (T-0088), and its permission modes with the one that it starts in (T-0152). It was recorded on 2026-12-19 in an empty folder: `claude` with the arguments of its first event, and the `get_settings` and `initialize` requests of its `input` on standard input. Claude Code answered each request with one line, in order, and ended at the end of its input. The owner set no effort in Claude Code, so it applied its own, `medium`. The first event holds the `arguments` and the `input` that the driver gives the host. Each later event holds a `line` that Claude Code printed, with the `offer` that the driver reads once it has read the lines before it. Claude Code names the mode it started in and gives no list of its modes, so the modes of the offer come from the driver. `src/tests/models.rs` replays it.

No recording holds an answer in the person's own words (T-0156). The documentation of the Agent SDK puts that text where the label of an option goes, and joins several labels with commas ([Handle approvals and user input](https://code.claude.com/docs/en/agent-sdk/user-input), read on 2026-12-24). The driver does the same, and puts the text after the labels. `src/tests/scenarios.rs` answers the question of `question.jsonl` that way.

## Format

One event for each line. `start` starts the session, or resumes it when it holds the identifier of Claude Code's session. Its `plan`, when it has one, is the plan that the host stored for the session and gives the driver when the session starts. `arguments` and `environment` are the arguments and the variables that the driver asks the host to start `claude` with. `line` is a line that Claude Code printed. `command` is what the person asked of the session, and `sent` is the frame that a working client wrote to Claude Code for it, as the recording harness wrote it. A test checks that the driver still writes exactly that. `actions` is what the driver returns for the event.

## How they were made

A script started `claude` with the arguments and the variables that the `start` event names, plus `--model haiku` and `--permission-mode default`, in an empty folder. It wrote the user messages and the control requests, answered each permission request as a person would, and logged both sides in order. The recordings made before the driver set `CLAUDE_CODE_ENABLE_TODO_TOOLS` ran without it, and `edits-and-plan.jsonl` passed `--tools` instead to get `TaskCreate` and `TaskUpdate`, which Claude Code leaves out in `-p` mode without one or the other. `not-signed-in.jsonl` runs with `CLAUDE_CONFIG_DIR` pointing at an empty folder. `resumed-plan.jsonl` holds the second of two runs in the same folder. The first run, not recorded, asked for a plan of two steps with only the first one completed, and the second resumed its session. The `plan` of its `start` event is the plan that the driver showed at the end of the first run, written by hand.

## What was replaced

- Paths of the machine became `/work/project`, `/home/user`, `/home/user/.claude` and `/tmp/claude`.
- Identifiers of sessions, messages, tool calls, requests and events became numbered values, the same one wherever the original repeats. Timestamps became `2026-12-17T00:00:00.000Z`.
- The `signature` members, which hold encrypted reasoning, became `signature`.
- Costs above zero became `0.01`.
- The `init` frame lost the lists of plugins, skills and agents, the list of MCP servers and the path of its socket. Its lists of slash commands hold only the built-in ones.
- The answer to `initialize` lost `account`, `pid`, `agents`, the folder of output styles and the custom model of the owner's provider. It keeps three built-in commands, the models of Claude Code, and the permission mode.
- In `cancelled-while-asking.jsonl`, `cancelled-while-running.jsonl`, `two-step-plan.jsonl` and `resumed-plan.jsonl`, the `init` frames also lost `served_by_anthropic`, which says who served the session, `memory_paths` and `written_at`. Their answers to `initialize` lost four custom models of the owner's provider.
- In `cancelled-while-running.jsonl`, the `task_id` and `run_id` of the task that runs the command became `task_01` and `run_01`.
- In `effort.jsonl`, the answer to `get_settings` lost `effective` and `sources`, which hold the person's variables and tokens, and the model of its `applied` member, a custom model of the owner's provider, became `claude-opus-5-5`. The answer to `initialize` lost what the one of `models.jsonl` lost.
- In `models.jsonl`, the answer to `get_settings` lost `effective` and `sources`, which hold the person's variables and tokens, and the model of its `applied` member, a custom model of the owner's provider, became `claude-opus-5-5`. The answer to `initialize` lost `account`, which names the provider and the source of the token, `pid`, `agents`, `user_output_styles_dir`, which holds a path of the machine, and four custom models of the owner's provider. It keeps the three built-in commands that the other recordings keep.

## Recording again

Run `claude` in a folder of its own, never in a repository, with the arguments and the variables that the driver returns. Write the lines of both sides, replace what the list above names, mark the commands of the person, and run the tests with `JADE_BLESS_RECORDINGS=1` to write the `actions` members. Read them before you commit, because a driver that is wrong blesses its own mistakes. When you record an older version of Claude Code, lower `OLDEST_SUPPORTED_VERSION` in `src/detection.rs`.
