import { List, Text, View } from "nsh";
import type { SessionRow } from "jade-interface-native";

interface SidebarProps {
  sessions: SessionRow[];
  selected: string | null;
  connection: string;
  onOpen: (identifier: string) => void;
  onCreate: () => void;
}

export function Sidebar(props: SidebarProps) {
  return (
    <View class="flex-1">
      <View role="button" class="mx-2 mb-2 px-2 py-1.5 rounded-md active:bg-accent" onPress={props.onCreate}>
        <Text class="text-sm text-foreground">New session</Text>
      </View>
      <List each={props.sessions} keyExtractor={(session) => session.identifier} estimatedItemSize={44} class="flex-1">
        {(session) => (
          <View
            role="button"
            class="mx-2 px-2 py-1.5 rounded-md"
            classList={{ "bg-accent": session().identifier === props.selected }}
            onPress={() => props.onOpen(session().identifier)}
          >
            <Text class="text-sm text-foreground line-clamp-1">{session().title}</Text>
            <Text class="text-xs text-muted-foreground">{`${session().agent}, ${session().state}`}</Text>
          </View>
        )}
      </List>
      <Text class="px-4 py-3 text-xs text-muted-foreground">{props.connection}</Text>
    </View>
  );
}
