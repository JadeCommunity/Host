# Recordings of Pi

Each file is a session of Pi 1.8.0 in RPC mode (`pi --mode rpc`), recorded on 2026-12-17 with the cheapest model the owner's provider offers and short prompts. The tests in `src/driver/tests/` replay them through the driver and compare the actions it returns with the `expect` member of each line. The format is described at the top of `src/driver/tests/recording.rs`.

| File | What it holds |
|---|---|
| `text-and-tool-call.jsonl` | Text, a `read` tool call and its result, usage, and the start of a session. |
| `edit-and-write.jsonl` | An `edit` and a `write` that Pi runs together, which become diffs, with thinking turned on. |
| `cancel.jsonl` | A turn that the person cancels while the text streams. |
| `retry-after-error.jsonl` | A provider that answers 529 once. Pi ends the run with `willRetry`, retries and settles. |
| `retry-exhausted.jsonl` | A provider that always answers 529. Pi gives up after three tries. |
| `not-signed-in.jsonl` | A configuration folder with no provider. Pi rejects the prompt. |
| `configuration.jsonl` | A change of model, a change of thinking level, and a model that does not exist. |
| `extension-dialogs.jsonl` | An extension command that opens `select`, `confirm`, `input` and `editor`. |
| `resumed-configuration.jsonl` | A session of Pi 1.10.0 that resumes on the model and the thinking level that the person had, with a prompt right after them. The defaults of Pi are another model and another level. |

`models.jsonl` is not a session. It is the run that lists the models of Pi 1.8.0 before any session exists (T-0078), with the thinking level that each one starts on when the person picks none (T-0088). It was recorded on 2026-12-19 in an empty folder: `pi` with the arguments that its first step expects, and the `get_state` and `get_available_models` commands of its `input` on standard input. `PI_CODING_AGENT_DIR` named a folder whose `settings.json` set the owner's default model and `defaultThinkingLevel` to `high`, next to the owner's `models.json` and `auth.json`. Pi answered each command with one line, in order, and ended at the end of its input. Each later step holds a line as `output`, and expects the models that the driver reads once it has read the lines before it. `src/driver/tests/models.rs` replays it.

The two retry recordings come from a local server that imitates the provider's Responses API. `resumed-configuration.jsonl` was recorded on 2026-12-24 with a local server that imitates a Chat Completions API and always answers `ok`. It holds the second of two runs: the first one, not recorded, made the session. Pi starts each command as it reads it, and it sets its default thinking level at the end of a `set_model`, so the driver sends the level and the prompt after the answer to that command (T-0154). The server logged the effort of each request: `low` in both runs, and `high` in the second one when the three commands went at once. The dialogs come from a small extension with one command, `/ask`, that calls each dialog method of `ctx.ui` in turn.

## What was replaced

- Paths of the machine and of the scratch folders became `/home/user/project`, `/home/user/.pi/agent` and `/usr/local/lib/node_modules/@earendil-works/pi-coding-agent`.
- The name and the address of the provider became `example`, `Example Router` and `https://models.example.com/v1`.
- The system message lost its sections and its list of tools, which hold the system prompt and the paths of the owner's installation.
- `resumed-configuration.jsonl` lost the slash commands that come from the owner's skills.
- The `thinkingSignature` members, which hold encrypted reasoning, were removed.

The `input` lines are what the driver wrote to Pi, and Pi accepted each one when the session was recorded. A test checks that the driver still writes exactly those.

## Recording again

Run Pi with `PI_CODING_AGENT_DIR` set to a folder of its own, so it never shares a session with the one that records. Write the lines of both sides, replace what the list above names, mark the commands of the person, and run the tests with `JADE_BLESS_RECORDINGS=1` to write the `expect` members. Read them before you commit, because a driver that is wrong blesses its own mistakes.
