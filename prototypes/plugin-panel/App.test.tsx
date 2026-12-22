import { open, test } from "nsh/test";
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
test("isolates the plugin", async () => {
  const app = await open("./App.tsx", { width: 1100, height: 640 });
  await wait(2500);
  console.log(app.texts().join("\n"));
  await app.screenshot("/tmp/nsh-vm/vm.png");
  await app.press("ping"); await wait(300); console.log("before loop", app.texts().filter((t) => /pongs/.test(t)).join());
  await app.press("reset"); await app.press("loop"); await wait(1500);
  console.log("during loop", app.texts().filter((t) => /gap/.test(t)).join());
  await app.press("ping"); await wait(500); console.log("after loop", app.texts().filter((t) => /pongs/.test(t)).join());
  await app.press("reset"); await app.press("memory"); await wait(2000); await app.press("ping"); await wait(500);
  console.log("after memory", app.texts().filter((t) => /pongs|gap/.test(t)).join());
}, 60000);
