// Throwaway: captures of the real window, for the review of the prototype.
import { expect, open, test } from "nsh/test";

for (const colorScheme of ["light", "dark"] as const) {
  test(`draws the window in ${colorScheme}`, async () => {
    const app = await open("../App.tsx", { width: 1200, height: 800, colorScheme });

    await app.waitFor("Connected");
    await app.press("New session >> nth=0");
    await app.waitFor("Terminal");
    await app.type("Prompt", "Explain the plan");
    await app.submit("Prompt");
    await app.waitFor("The reply ends here.");
    await app.press("Terminal");
    await new Promise((resolve) => setTimeout(resolve, 1500));
    for (const key of "echo hello; ls -G /; stty size") await app.keyboard.press(key === " " ? "Space" : key);
    await app.keyboard.press("Enter");
    await new Promise((resolve) => setTimeout(resolve, 2500));
    await app.screenshot(`/tmp/janp/window-${colorScheme}.png`);

    expect(app.shows("Explain the plan")).toBe(true);
  });
}
