import { Clipboard, host, mount, nativeModule, signal, Storage, Text, View } from "nsh";
import fs from "fs/promises";
import { run } from "process";

const lines = signal<string[]>([]);
const add = (line: string) => { lines.set([...lines(), line]); };
const attempt = async (name: string, body: () => unknown) => {
  try { return name + ": REACHED " + String(await body()).slice(0, 60); } catch (error: any) { return name + ": blocked " + (error?.code ?? String(error)).slice(0, 80); }
};

async function probe() {
  const results = [
    "main globals: " + ((globalThis as any).jadeSecret === undefined ? "blocked undefined" : "REACHED"),
    await attempt("network", () => fetch("https://example.com").then((r) => r.status)),
    await attempt("file", () => fs.readFile("/etc/hosts", "utf8")),
    await attempt("process", () => run("ls", [])),
    await attempt("clipboard", () => Clipboard.readText()),
    await attempt("main storage", () => { const value = (Storage as any).getItem?.("jade") ?? (Storage as any).get?.("jade"); if (value == null) throw new Error("empty"); return value; }),
    await attempt("rust module", () => nativeModule<any>("vm-native").Bridge.openSecret()),
    await attempt("rust module, claimed", () => nativeModule<any>("vm-native").Bridge.claim()),
    await attempt("other host call", () => host.call("secret")),
  ];
  for (const line of results) add(line);
  const answer = await host.call("request", { name: "list" });
  add("host answered: " + JSON.stringify(answer));
  await host.call("request", { name: "report", results });
}
probe();

host.on("event", async (event: any) => {
  if (event.name === "loop") while (true) {}
  if (event.name === "memory") { const all: unknown[] = []; while (true) all.push(new Array(100000).fill(1)); }
  if (event.name === "ping") await host.call("request", { name: "pong" });
});

mount(() => (
  <View class="flex-1 p-4 gap-1">
    <Text class="text-lg font-semibold text-foreground">Plugin</Text>
    <Each of={lines()}>{(line) => <Text class="text-xs text-foreground">{line()}</Text>}</Each>
  </View>
));
