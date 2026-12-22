import { List, signal, Text, View } from "nsh";
import { Input, TextView } from "nsh/base";
import type { TranscriptReading, TranscriptRow } from "jade-interface-native";

interface ConversationProps {
  transcript: TranscriptReading;
  onPrompt: (session: string, text: string) => void;
}

export function Conversation(props: ConversationProps) {
  const draft = signal("");

  const send = () => {
    const session = props.transcript.session;
    const text = draft().trim();
    if (!session || text === "") return;

    draft.set("");
    props.onPrompt(session, text);
  };

  return (
    <View class="flex-1">
      <List
        each={props.transcript.rows}
        keyExtractor={(row) => row.identifier}
        alignment="bottom"
        estimatedItemSize={80}
        class="flex-1"
      >
        {(row, index) => (
          <Entry
            row={row()}
            streaming={props.transcript.running && index() === props.transcript.rows.length - 1}
          />
        )}
      </List>
      <View class="mx-6 mb-5 rounded-xl border border-border bg-card px-3 py-2">
        <Input
          value={draft()}
          onChange={({ value }) => draft.set(value)}
          onSubmit={send}
          placeholder="Ask the agent"
          accessibilityLabel="Prompt"
          class="text-sm text-foreground"
        />
      </View>
    </View>
  );
}

function Entry(props: { row: TranscriptRow; streaming: boolean }) {
  return (
    <View class="px-6 py-2">
      <If
        when={props.row.kind === "assistant"}
        else={
          <Text class={props.row.kind === "user" ? "self-end rounded-xl bg-muted px-3 py-2 text-sm text-foreground" : "text-xs text-muted-foreground"}>
            {props.row.text}
          </Text>
        }
      >
        <TextView markdown={props.row.text} options={{ streaming: props.streaming }} selectable />
      </If>
    </View>
  );
}
