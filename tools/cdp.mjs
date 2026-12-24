// A minimal client for the Chrome DevTools protocol, for the tests.
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function connect(port, match = () => true) {
  let page;
  for (let i = 0; i < 400 && !page; i++) {
    try {
      const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      page = pages.find((p) => p.type === "page" && match(p));
    } catch {}
    if (!page) await sleep(100);
  }
  if (!page) throw new Error("no page to connect to");
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
  let last = 0;
  const waiting = new Map();
  const logs = [];
  const events = new Map();
  socket.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) {
      const { resolve, reject } = waiting.get(m.id);
      waiting.delete(m.id);
      m.error ? reject(new Error(m.error.message)) : resolve(m.result);
    } else if (events.has(m.method)) {
      events.get(m.method)(m.params);
      events.delete(m.method);
    } else if (m.method === "Runtime.exceptionThrown") {
      logs.push(`exception: ${m.params.exceptionDetails.exception?.description}`);
    } else if (m.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(m.params.type)) {
      logs.push(m.params.args.map((a) => a.value ?? a.description).join(" "));
    } else if (m.method === "Page.javascriptDialogOpening") {
      send("Page.handleJavaScriptDialog", { accept: true });
    }
  };
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      waiting.set(++last, { resolve, reject });
      socket.send(JSON.stringify({ id: last, method, params }));
    });
  await send("Runtime.enable");
  await send("Page.enable");

  const evaluate = async (expression) => {
    const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description);
    return r.result.value;
  };
  const until = async (expression, what = expression, ms = 20000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) {
      if (await evaluate(expression)) return;
    }
    throw new Error(`timed out waiting for: ${what}\n${logs.join("\n")}`);
  };
  return {
    send, evaluate, until, logs,
    // The next event of this kind.
    next: (method) => Promise.race([
      new Promise((resolve) => events.set(method, resolve)),
      sleep(10000).then(() => Promise.reject(new Error(`no ${method}`))),
    ]),
    ready: () => until(`!!globalThis.hexaBack && !document.getElementById("status")`, "the app to start"),
    async click(x, y) {
      const at = { x, y, button: "left", clickCount: 1 };
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
      await send("Input.dispatchMouseEvent", { type: "mousePressed", ...at });
      await sleep(40);
      await send("Input.dispatchMouseEvent", { type: "mouseReleased", ...at });
      await sleep(250);
    },
    async tap(x, y) {
      await send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
      await sleep(40);
      await send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await sleep(350);
    },
    async type(text) {
      for (const char of text) {
        if (char === "\n") await this.key("Enter", 13, 0, "\r");
        else await send("Input.insertText", { text: char });
        await sleep(25);
      }
      await sleep(100);
    },
    // Modifiers: 1 Alt, 2 Ctrl, 8 Shift.
    async key(code, vk, modifiers = 0, text) {
      const key = code.replace(/^(Key|Digit)/, "");
      const event = { code, key: key.length === 1 ? key.toLowerCase() : key, modifiers, windowsVirtualKeyCode: vk };
      await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", text, ...event });
      await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
      await sleep(120);
    },
    async screenshot(path) {
      const { writeFile } = await import("node:fs/promises");
      const { data } = await send("Page.captureScreenshot", { format: "png" });
      await writeFile(path, Buffer.from(data, "base64"));
    },
    close: () => socket.close(),
  };
}
