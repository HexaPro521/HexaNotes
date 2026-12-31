// Checks the built website in Chrome: node tools/test_web.mjs [folder for screenshots]
import { spawn } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { server } from "./serve.mjs";
import { connect, sleep } from "./cdp.mjs";

const PORT = 8194;
const DEBUG = 9394;
const temp = mkdtempSync(join(tmpdir(), "hexanotes-web-"));
const shots = process.argv[2];
const url = `http://localhost:${PORT}/`;
let failures = 0;
const check = (what, ok) => {
  console.log(`${ok ? "ok    " : "FAILED"} ${what}`);
  if (!ok) failures += 1;
};
const waitFor = async (test) => {
  for (let i = 0; i < 100; i++, await sleep(100)) if (test()) return true;
  return false;
};
// Looks for text in the stored database.
const stored = (text) => `new Promise((done) => {
  const open = indexedDB.open("hexanotes");
  open.onsuccess = () => {
    const get = open.result.transaction("state").objectStore("state").get("db");
    get.onsuccess = () => {
      open.result.close();
      done(!!get.result && new TextDecoder("latin1").decode(get.result).includes(${JSON.stringify(text)}));
    };
  };
})`;

// A browser left over from an interrupted run would answer instead of the new one.
if (await fetch(`http://127.0.0.1:${DEBUG}/json/version`).then(() => true, () => false)) {
  console.log(`FAILED another browser is using port ${DEBUG}; close it first`);
  process.exit(1);
}
await new Promise((r) => server.listen(PORT, "127.0.0.1", r));
const chrome = spawn(
  process.env.CHROME ?? "C:/Program Files/Google/Chrome/Application/chrome.exe",
  ["--headless=new", `--remote-debugging-port=${DEBUG}`, `--user-data-dir=${join(temp, "profile")}`,
    "--no-first-run", "--window-size=1200,760", "about:blank"],
);
try {
  const page = await connect(DEBUG);
  await page.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: temp });
  await page.send("Page.navigate", { url });
  await page.ready();
  await sleep(500);

  await page.key("KeyN", 78, 1);
  await sleep(300);
  await page.type("Quokka title\nZebra body");
  await page.until(stored("Zebra body"), "the note to be stored");
  check("typing is stored", await page.evaluate(stored("Quokka title")));

  await page.send("Target.createTarget", { url: `${url}?second` });
  const second = await connect(DEBUG, (p) => p.url.includes("second"));
  await second.until(`document.getElementById("status")?.textContent.includes("already open")`, "the second tab to refuse");
  check("a second tab refuses to open", true);
  await second.send("Page.close");

  // Menu > Export all as .hexanotes
  await page.click(165, 22);
  if (shots) await page.screenshot(join(shots, "web-menu.png"));
  await page.click(200, 147);
  const zip = () => readdirSync(temp).find((f) => f.endsWith(".hexanotes"));
  check("export downloads a .hexanotes file", await waitFor(zip));

  // Menu > Import notes, with a file of our own and then the export.
  const importing = async (file) => {
    await page.send("Page.setInterceptFileChooserDialog", { enabled: true });
    const chooser = page.next("Page.fileChooserOpened");
    await page.click(165, 22);
    await page.click(200, 120);
    const { backendNodeId } = await chooser;
    await page.send("DOM.setFileInputFiles", { files: [file], backendNodeId });
  };
  const own = join(temp, "Imported.md");
  writeFileSync(own, "# Imported\n\nWombat body\n");
  await importing(own);
  await page.until(stored("Wombat body"), "the import to be stored");
  check("a Markdown file can be imported", true);
  if (zip()) {
    check("the export holds the notes", readFileSync(join(temp, zip())).includes("Quokka title.md"));
  }

  // The Image button, then Split view to show it.
  const chooser = page.next("Page.fileChooserOpened");
  await page.click(1127, 91);
  const icon = fileURLToPath(new URL("../web/icon-192.png", import.meta.url));
  await page.send("DOM.setFileInputFiles", { files: [icon], backendNodeId: (await chooser).backendNodeId });
  await page.until(stored("](attachments/"), "the image to be stored");
  await page.click(995, 22);
  check("an image can be inserted", true);

  // The Draw button next to it, a line, and Done.
  await page.click(517, 121);
  const mouse = (type, x, y) => page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
  await mouse("mousePressed", 200, 200);
  for (let i = 1; i <= 20; i++) await mouse("mouseMoved", 200 + i * 20, 200 + Math.sin(i / 3) * 60);
  await mouse("mouseReleased", 600, 200);
  await sleep(200);
  if (shots) await page.screenshot(join(shots, "web-draw.png"));
  await page.click(757, 26);
  await page.until(stored("](attachments/drawing.png)"), "the drawing to be stored");
  await sleep(500);
  if (shots) await page.screenshot(join(shots, "web-drawn.png"));
  check("a drawing can be made", true);

  await sleep(1000);
  await page.send("Page.reload");
  await sleep(500);
  await page.ready();
  await sleep(500);
  check("notes survive a reload", await page.evaluate(stored("Zebra body")));
  if (shots) await page.screenshot(join(shots, "web-reloaded.png"));

  await page.evaluate("navigator.serviceWorker.ready.then(() => true)");
  await page.send("Page.reload");
  await sleep(1500);
  await page.ready();
  server.close();
  server.closeAllConnections();
  await sleep(300);
  await page.send("Page.reload");
  await sleep(1000);
  await page.ready().then(() => check("works offline", true), () => check("works offline", false));
  check(`no errors in the console ${page.logs}`, page.logs.length === 0);
} catch (e) {
  check(e.message, false);
} finally {
  chrome.kill();
  server.close();
  server.closeAllConnections();
}
process.exit(failures ? 1 : 0);
