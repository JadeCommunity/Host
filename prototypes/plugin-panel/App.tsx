import { mount, nativeComponent, type NativeComponentRef, signal, Storage, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { Bridge } from "vm-native";
import source from "./plugin-source";

(globalThis as any).jadeSecret = "global";
(Storage as any).setItem?.("jade", "stored") ?? (Storage as any).set?.("jade", "stored");
const claimed = Bridge.claim();

const Plugin = nativeComponent<{ source: string }, { request: { identifier: number; data: any } }>("jade.plugin", { props: ["source"], events: ["request"] });
const report = signal<string[]>([]);
const pongs = signal(0);
const largestGap = signal(0);
let last = Date.now();
setInterval(() => { const now = Date.now(); if (now - last > largestGap()) largestGap.set(now - last); last = now; }, 20);

function App() {
  let plugin: NativeComponentRef | undefined;
  const button = (name: string) => <View role="button" class="px-2 py-1 rounded bg-muted" onPress={() => plugin?.command("event", { name })}><Text class="text-foreground">{name}</Text></View>;
  return (
    <View class="flex-1 flex-row bg-background">
      <View class="w-80 p-4 gap-1 bg-muted">
        <Text class="text-foreground">{`Jade: ${claimed}`}</Text>
        <Text class="text-foreground">{`pongs ${pongs()}`}</Text>
        <Text class="text-foreground">{`gap ${largestGap()}`}</Text>
        {button("loop")}{button("memory")}{button("ping")}
        <View role="button" onPress={() => largestGap.set(0)}><Text class="text-foreground">reset</Text></View>
        <Each of={report()}>{(line) => <Text class="text-xs text-foreground">{line()}</Text>}</Each>
      </View>
      <Plugin ref={(node) => (plugin = node)} source={source} style={{ flex: 1 }} onRequest={({ identifier, data }) => {
        if (data.name === "report") report.set(data.results);
        if (data.name === "pong") pongs.set(pongs() + 1);
        plugin?.command("answer", { identifier, value: data.name === "list" ? [{ title: "First pull request" }] : null });
      }} />
    </View>
  );
}
mount(() => <Window id="main"><App /></Window>);
