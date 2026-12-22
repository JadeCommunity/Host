import { mount, signal, Text, View } from "nsh";
import { TitleBar } from "nsh/base";
import { Window } from "nsh/desktop";
import { Host } from "jade-interface-native";
import { Conversation } from "./src/Conversation";
import { Sidebar } from "./src/Sidebar";
import { ShellTerminal } from "./src/ShellTerminal";

const connection = await Host.connection();
const sessions = await Host.sessions();
const transcript = await Host.transcript();

const failure = signal<string | null>(null);
const report = (error: unknown) => failure.set(error instanceof Error ? error.message : String(error));

Host.connect().catch(report);

function open(identifier: string) {
  Host.follow(identifier).catch(report);
}

async function create() {
  try {
    open(await Host.createSession());
  } catch (error) {
    report(error);
  }
}

function App() {
  const terminalOpen = signal(false);

  return (
    <View class="flex-1 flex-row bg-background">
      <View class="w-64 bg-muted border-r border-border">
        <TitleBar class="h-9" />
        <Sidebar
          sessions={sessions()}
          selected={transcript().session ?? null}
          connection={connection().label}
          onOpen={open}
          onCreate={create}
        />
      </View>
      <View class="flex-1">
        <TitleBar class="h-9 items-center justify-end">
          <View
            role="button"
            accessibilityLabel="Terminal"
            class="px-3 py-1 mr-2 rounded-md active:bg-muted"
            onPress={() => terminalOpen.set(!terminalOpen())}
          >
            <Text class="text-xs text-muted-foreground">Terminal</Text>
          </View>
        </TitleBar>
        <If when={failure()}>
          <Text class="px-6 py-2 text-xs text-destructive">{failure()}</Text>
        </If>
        <Conversation transcript={transcript()} onPrompt={(session, text) => Host.prompt(session, text).catch(report)} />
        <If when={terminalOpen()}>
          <ShellTerminal />
        </If>
      </View>
    </View>
  );
}

mount(() => (
  <Window id="main" title="Jade" titleBar={{ style: "hidden" }} defaultSize={{ width: 1200, height: 800 }}>
    <App />
  </Window>
));
