The runner: the component that executes a plugin written in JavaScript (D-0112).

It holds the engine `QuickJS`. The host compiles it once, starts an instance of it for each plugin and loads the `server.js`
of the plugin into it. The runner exports the interfaces of `wit/host.wit` that a plugin exports, and passes each call on to
the JavaScript, so the host calls such a plugin as it calls a component. What the host and the runner have between them
besides is in `wit/runner.wit` of this crate.

# What a server.js is

One ES module in one file, with everything it needs inside. The `plugin.toml` of the plugin names it with
`server = "server.js"`, which takes the place of `component`. The only modules it can import are `jade:host/programs`,
`jade:host/background-programs`, `jade:host/changes` and `jade:host/worktrees`. Any other import fails the load with an error
that names the module.

The module runs once in each instance, before the first call. It can use `await` at the top level. The host runs a plugin
in up to two instances, one for the sessions and one for detection and the listing of models (D-0105), and they share no
state. After a call that passed a limit, the next call starts a new instance and runs the module again.

# What it exports

`agents` always, `driver` when the `plugin.toml` of the plugin has `exports = ["driver"]`, `programEvents` when it has
`interfaces = ["background-programs"]`, `changeEvents` when it has a view of the kind `changes`, and `worktreeEvents` when it
has `exports = ["worktree-events"]`. Each is an object, or an instance of a class, with every function below. The runner
checks that they are there when it loads the module, and calls each one as a method of its object. A function returns its
answer or a promise of it.

```ts
export const agents: {
	detect(agent: string, settings: Setting[]): Answer<Status>;
};

export const driver: {
	start(session: SessionStart): Answer<Launch>;
	onOutput(session: string, line: string): Answer<Action[]>;
	onCommand(session: string, command: Command): Answer<Action[]>;
	onExit(session: string, code: number | undefined): Answer<Action[]>;
	listModels(agent: string, settings: Setting[]): Answer<Listing>;
	onListingOutput(agent: string, line: string): Answer<ListingAnswer | undefined>;
};

export const programEvents: {
	onEnded(ended: EndedProgram): Answer<unknown>;
};

export const changeEvents: {
	onLook(look: Look): Answer<unknown>;
	onFile(request: FileRequest): Answer<unknown>;
};

export const worktreeEvents: {
	onList(request: ListRequest): Answer<unknown>;
	onCheck(request: CheckRequest): Answer<unknown>;
};

type Answer<Value> = Value | PromiseLike<Value>;

type Setting = {
	key: string;
	value:
		| { tag: "text"; val: string }
		| { tag: "number"; val: number }
		| { tag: "integer"; val: bigint }
		| { tag: "boolean"; val: boolean };
};

type Status = {
	version?: string;
	signIn: { tag: "unknown" } | { tag: "signed-in" } | { tag: "required"; val: string };
	support: { tag: "supported" } | { tag: "unsupported"; val: string };
};

type SessionStart = {
	session: string;
	agent: string;
	folder: string;
	agentSession?: string;
	plan: string;
	model?: { model: string; effort?: string };
	mode?: string;
	settings: Setting[];
};

type Launch = { arguments: string[]; environment: Variable[]; actions: Action[] };

type Listing = { arguments: string[]; environment: Variable[]; input: Uint8Array };

type ListingAnswer = { tag: "write"; val: Uint8Array } | { tag: "offer"; val: string };

type Variable = { name: string; value: string };

type Command =
	| { tag: "prompt"; val: string }
	| { tag: "cancel" }
	| { tag: "answer-permission"; val: { request: string; option: string } }
	| { tag: "answer-question"; val: { question: string; answer: string } }
	| { tag: "change-configuration"; val: { option: string; value: string } };

type Action =
	| { tag: "emit"; val: string }
	| { tag: "write"; val: Uint8Array }
	| { tag: "ask-permission"; val: string }
	| { tag: "ask-question"; val: string }
	| { tag: "end-turn"; val?: string }
	| { tag: "sign-in-required"; val: string }
	| { tag: "stop" };

type EndedProgram = {
	program: number;
	outcome:
		| { tag: "exited"; val: number }
		| { tag: "signaled" }
		| { tag: "not-started" }
		| { tag: "folder-refused" }
		| { tag: "timed-out" }
		| { tag: "output-too-large" };
	outputBytes: number;
	standardError: string;
};

type Look = {
	number: number;
	session: string;
	folder: string;
	comparison: string;
	edited: string[];
	files: boolean;
};

type FileRequest = {
	number: number;
	session: string;
	comparison: string;
	repository: string;
	path: string;
	oldPath?: string;
};
```

`wit/host.wit` says what each function and each value means, and which strings hold the JSON of a type of `jade-protocol`.

# What it can call

```ts
declare module "jade:host/programs" {
	export function find(name: string): string | undefined;

	export function run(
		name: string,
		arguments_: string[],
		limits: { timeoutMilliseconds: number; outputBytes: number },
	): { exitCode: number; standardOutput: string; standardError: string };
}
```

`run` returns when the program ended. No other code of the plugin runs meanwhile, neither a timer nor another fiber.

A run that fails throws an `Error` whose `name` is `"ComponentError"` and whose `payload` is `"not-declared"`,
`"not-found"`, `"timed-out"` or `"output-too-large"`. An argument of a wrong type throws a `TypeError`.

The module can always be imported. What it reaches is up to the host. Without `interfaces = ["programs"]` in
`plugin.toml`, while the module loads and during every function of the driver, `find` gives `undefined` and `run` throws
`"not-declared"`.

```ts
declare module "jade:host/background-programs" {
	export function start(
		name: string,
		arguments_: string[],
		folder: string,
		limits: { timeoutMilliseconds: number; outputBytes: number },
	): number;

	export function read(program: number, offset: number, length: number): Uint8Array | undefined;

	export function release(program: number): void;
}
```

`start` returns at once with the number of the program, and the plugin goes on. The host calls `programEvents.onEnded` once
the program is over. No promise can wait for that, because the event is a call of its own, after the one that started the
program. The output stays in the host. `read` gives a part of it, and `release` lets the host forget it, or ends a program
that runs. A program that the host does not take is thrown as a failure of `run` is, with the payload `"not-declared"`,
`"not-found"`, `"argument-refused"` or `"too-many-programs"`. `wit/host.wit` has the folders and the bounds.

```ts
declare module "jade:host/changes" {
	export function answerLook(look: number, answer: string): void;

	export function answerFile(
		request: number,
		content: { tag: "patch"; val: number } | { tag: "binary" } | { tag: "too-large" } | { tag: "gone" },
	): void;

	export function fail(number: number, problem: string): void;
}
```

The host asks through `changeEvents`, and each question has a `number`. The plugin answers with that number, in the same
call or in a later one, such as `programEvents.onEnded`. What `onLook` and `onFile` return has no meaning. When one of them
throws, the client gets the message of the error.

```ts
declare module "jade:host/worktrees" {
	export function answerList(number: number, answer: string): void;

	export function answerCheck(number: number, answer: string): void;

	export function fail(number: number, problem: string): void;
}
```

The host asks about repositories and their worktrees through `worktreeEvents`, and the plugin answers in the same way.

The `settings` interface of `wit/host.wit` has only types. The settings come as arguments.

# How values cross

As in the JavaScript tools of the component model (`jco` and `ComponentizeJS`), so types that they generate from
`wit/host.wit` fit. One thing differs: the name of an imported module has no version.

| WIT | JavaScript |
| --- | --- |
| a name with hyphens, of a function or a field | the name in camel case |
| `string` | a string. Half of a surrogate pair becomes U+FFFD |
| `bool`, `s32`, `u32`, `f64` | a boolean or a number |
| `s64` | a `bigint` |
| `list<u8>` | a `Uint8Array` |
| any other `list` | an array |
| `option` | the value or `undefined`. The runner also takes `null` |
| `record` | an object. The runner ignores fields that it does not know |
| `variant` | `{ tag, val }`, where `tag` keeps its hyphens. `val` is absent in a case without a value |
| `enum` | a string |
| `result` of a function | the value is returned, and the error is the `payload` of an `Error` that is thrown |

A value that does not fit fails the call, and the message says where it is: `driver.onOutput returned a value that the
host cannot take: [2].val: expected a string, found undefined`.

# How errors cross

A function that throws, or whose promise is rejected, fails the call of the host. The host gets a message and a stack:

```text
ProgramFailure: no version
    at detect (server.js:12:9)
Caused by: ComponentError: pi: it is not on the PATH of the host
    at detect (server.js:10:3)
```

The message is the `name` and the `message` of the error. The stack is its `stack`, followed by each `cause`. A value that
is thrown and is no error gives its text or its JSON, without a stack. Lines and columns count from 1 in the `server.js`
that the host loaded, as a source map does. `Error.stackTraceLimit` is 10, and the plugin can raise it.

The host shows the message to the person, as the error of the session, and cuts it at 2,000 bytes. It writes the message
and the stack to `logs/plugins.log` in its state directory, with the function that it called.

The instance and its state stay, and the next call works. A session whose call failed ends, and the other sessions of the
plugin go on.

An error that nobody waits for does not fail a call. This is a timer that throws, a microtask that throws, or a rejected
promise that has no handler once the microtasks ran. It goes to the same log as `Uncaught`, with its stack.

A source that does not parse, that throws while it loads or that lacks an export fails to load, with the same message and
stack. The stack of a `SyntaxError` is the place where it is.

# What a call leaves behind

Code of a plugin runs only during a call. The call ends as soon as its answer is there and the microtasks have run, and it
does not wait for anything else. A timer that is still set, and every promise or fiber that waits for it, then stops where
it is. It stays in the instance, and nothing runs until the next call.

The next call into the same instance first runs each timer that came due meanwhile, once and in the order of their times,
and then calls the function. An interval that came due several times runs once. While that call waits for its own answer,
the timers go on as usual.

So a fiber that a call leaves in the background goes on late, by the rules of the call that it goes on in, and has no
way to give the host an action. It is lost with the instance. Work that must be done belongs in the answer.

A call whose answer waits for a promise fails at once when no timer is left, because nothing could settle the promise. A
call that waits longer than the limit of the host ends there, and its instance with it.

# Globals

Those of ECMAScript, and:

- `setTimeout`, `clearTimeout`, `setInterval` and `clearInterval`. A delay is a number of milliseconds, and an interval
  takes at least 1. A timer is identified by a number.
- `queueMicrotask`.
- `console` with `debug`, `trace`, `log`, `info`, `warn`, `error`, `group`, `groupCollapsed` and `groupEnd`, which write to
  `logs/plugins.log`. A string is written as it is, an error with its stack, and an object as JSON. The host cuts an
  entry at 16 KB.
- `TextEncoder` with `encode`, and `TextDecoder` with `fatal`, `ignoreBOM` and `stream`, for UTF-8 only.
- `performance.now`, `atob`, `btoa` and `DOMException`.

There is no `Intl`, `URL`, `AbortController`, `structuredClone`, `crypto`, `fetch`, `process` or `require`. The time zone is
UTC. In Effect, this leaves out `Effect.tryPromise` with a function that takes the signal, `Effect.abortSignal` and the time
zones of `DateTime`.

# Limits

The limits of the host for every plugin apply (D-0034, D-0087). The memory holds the engine too, which takes 1.4 MB, and
a bundle with Effect takes 3 MB more. Functions can call each other about 900 deep, and then get a `RangeError`.

# For the host

- `script.load` comes first and once. After it failed, the instance is of no use.
- A call that failed calls `reports.fail` and then returns a value without a meaning, because the functions of
  `wit/host.wit` have no error. The host looks for the failure after each call.
- The engine stops a recursion by its own count of the stack. The host must give the code of a component a stack of 8 MB
  (`Config::max_wasm_stack`), or that stack ends first, and the call traps and loses the instance. Nested brackets in
  `JSON.parse` need the most, between 3 and 4 MB on an M1.
