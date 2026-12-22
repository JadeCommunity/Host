import { Context, Effect, Fiber, Layer, Schema } from "effect";
declare const __callHost: (name: string, payload: string) => string;
const PullRequests = Schema.Array(Schema.Struct({ title: Schema.String, url: Schema.String }));
class Programs extends Context.Service<Programs, { readonly run: (program: string) => Effect.Effect<string, Error> }>()("jade/Programs") {}
const live = Layer.succeed(Programs, { run: (program) => Effect.try({ try: () => __callHost("programs.run", program), catch: (cause) => cause as Error }) });
const Line = Schema.fromJsonString(Schema.Struct({ type: Schema.optional(Schema.String) }));
const decodeLine = Schema.decodeUnknownSync(Line);
let count = 0;
const requests: Record<string, (payload: string) => Effect.Effect<unknown, unknown, Programs>> = {
  list: () => Effect.gen(function* () { const programs = yield* Programs; return yield* Schema.decodeUnknownEffect(Schema.fromJsonString(PullRequests))(yield* programs.run("gh")); }),
  denied: () => Effect.gen(function* () { const programs = yield* Programs; return yield* programs.run("rm"); }),
  sleep: () => Effect.gen(function* () { const fiber = yield* Effect.forkChild(Effect.sleep("30 millis").pipe(Effect.as("slept"))); yield* Effect.sleep("10 millis"); return yield* Fiber.join(fiber); }),
  line: (payload) => Effect.sync(() => { decodeLine(payload); return ++count; }),
  count: () => Effect.sync(() => ++count),
  loop: () => Effect.sync(() => { while (true) {} }),
  memory: () => Effect.sync(() => { const all: unknown[] = []; while (true) all.push(new Array(100000).fill(1)); }),
};
(globalThis as any).plugin = { handle: (name: string, payload: string) => Effect.runPromise(requests[name]!(payload).pipe(Effect.provide(live), Effect.map((value) => JSON.stringify(value)))) };
