// Throwaway: the CPU time of the interface per turn, as the transcript grows by 10 KB each turn.
import { open, test } from "nsh/test";

test("streams into a long transcript", async () => {
  const app = await open("../App.tsx", { width: 1200, height: 800 });

  await app.waitFor("Connected");
  await app.press("New session >> nth=0");
  await new Promise((resolve) => setTimeout(resolve, 1500));

  for (let turn = 1; turn <= 40; turn++) {
    await app.type("Prompt", `Turn ${turn}`);
    await app.submit("Prompt");
    console.log(`TURN ${turn} ${Date.now()}`);
    await new Promise((resolve) => setTimeout(resolve, 3600));
  }

  console.log(`TURN 41 ${Date.now()}`);
  await app.screenshot("/tmp/janl/long.png");
}, 400_000);
