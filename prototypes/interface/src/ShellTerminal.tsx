import { cleanup } from "nsh";
import type { TerminalRef } from "nsh/base";
import { Terminal } from "nsh/base";
import { Shell } from "jade-interface-native";

export function ShellTerminal() {
  let terminal: TerminalRef | undefined;
  const shell = new Shell();

  async function show() {
    for (let output = await shell.read(); output != null; output = await shell.read()) terminal?.write(output);
  }

  show();

  cleanup(() => shell.dispose());

  return (
    <Terminal
      ref={(reference) => {
        terminal = reference;
        reference.focus();
      }}
      onData={({ data }) => shell.write(data)}
      onResize={({ cols, rows }) => shell.resize(cols, rows)}
      accessibilityLabel="Shell"
      class="h-64 border-t border-border px-3 py-2"
    />
  );
}
