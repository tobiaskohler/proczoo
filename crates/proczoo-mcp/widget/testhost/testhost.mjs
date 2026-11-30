// Local test host for the proczoo widget.
//   node testhost/testhost.mjs [path/to/proczoo] [--port 8765]
// Starts the MCP server over stdio, then serves a page on 127.0.0.1 that
// embeds the widget exactly like a chat host would (sandboxed iframe +
// AppBridge). Not part of proczoo; a development tool only.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { build } from "esbuild";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const portIx = args.indexOf("--port");
const port = portIx >= 0 ? Number(args[portIx + 1]) : 8765;
const exe = args.find((a, i) => !a.startsWith("--") && args[i - 1] !== "--port")
  ?? resolve(here, "..", "..", "..", "..", "target", "debug", process.platform === "win32" ? "proczoo.exe" : "proczoo");

const child = spawn(exe, ["mcp"], { stdio: ["pipe", "pipe", "inherit"] });
child.on("exit", (code) => { console.error(`server exited (${code})`); process.exit(1); });
let nextId = 1;
const pending = new Map();
createInterface({ input: child.stdout }).on("line", (line) => {
  const msg = JSON.parse(line); // anything that is not JSON-RPC on stdout is a bug
  if (msg.id !== undefined && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
});
const request = (method, params) => new Promise((res) => {
  const id = nextId++;
  pending.set(id, res);
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
});

const init = await request("initialize", {
  protocolVersion: "2025-11-25",
  capabilities: { extensions: { "io.modelcontextprotocol/ui": { mimeTypes: ["text/html;profile=mcp-app"] } } },
  clientInfo: { name: "proczoo-testhost", version: "0.0.0" },
});
child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
console.error(`connected to ${init.result.serverInfo.name}`);

const bundle = await build({
  entryPoints: [join(here, "host.ts")], bundle: true, format: "iife", write: false, logLevel: "warning",
});
const hostJs = bundle.outputFiles[0].text.replaceAll("</script", "<\\/script");
const page = `<!doctype html><meta charset="utf-8"><title>proczoo test host</title>
<style>body{font:13px ui-monospace,monospace;margin:16px;background:#333c57;color:#f4f4f4}
body[data-theme=light]{background:#94b0c2;color:#1a1c2c}#log{white-space:pre;font-size:11px;opacity:.8}</style>
<h3>proczoo test host (not a real chat host)</h3><div id="frame"></div><pre id="log"></pre>
<script>${hostJs}</script>`;

createServer(async (req, res) => {
  if (req.method === "POST" && req.url === "/rpc") {
    let body = "";
    for await (const chunk of req) body += chunk;
    const { method, params } = JSON.parse(body);
    if (method !== "tools/call") { res.writeHead(400).end(); return; }
    const reply = await request(method, params);
    res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(reply));
  } else if (req.url === "/widget") {
    const reply = await request("resources/read", { uri: "ui://proczoo/zoo.html" });
    res.writeHead(200, { "content-type": "text/html" }).end(reply.result.contents[0].text);
  } else if (req.url === "/" || req.url.startsWith("/?")) {
    res.writeHead(200, { "content-type": "text/html" }).end(page);
  } else res.writeHead(404).end();
}).listen(port, "127.0.0.1", () => console.error(`open http://127.0.0.1:${port}/  (add ?theme=light for light mode)`));
