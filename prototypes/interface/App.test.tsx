// Needs the scripted host of crates/jade-host/examples/scripted_host.rs, on JADE_STATE_DIRECTORY.
import { expect, open, test } from "nsh/test";

test("streams a reply of the host into the conversation", async () => {
  const app = await open("./App.tsx", { platform: "macos", width: 1200, height: 800 });

  await app.waitFor("Connected");
  await app.press("New session >> nth=0");
  await app.waitFor("scripted, active");
  await app.type("Prompt", "Explain the plan");
  await app.submit("Prompt");
  await app.waitFor("The reply ends here.");

  expect(app.shows("Explain the plan")).toBe(true);
});
