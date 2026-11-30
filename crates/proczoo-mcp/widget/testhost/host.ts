// Browser half of the local test host: embeds the widget in a sandboxed
// iframe via the official AppBridge and forwards its tool calls to /rpc.
import { AppBridge, PostMessageTransport } from "@modelcontextprotocol/ext-apps/app-bridge";

const log = (msg: string) => {
  const el = document.getElementById("log")!;
  el.textContent = `${new Date().toISOString().slice(11, 19)} ${msg}\n${el.textContent}`.slice(0, 4000);
};

async function rpc(method: string, params: unknown) {
  const r = await fetch("/rpc", { method: "POST", body: JSON.stringify({ method, params }) });
  const body = await r.json();
  if (body.error) throw new Error(JSON.stringify(body.error));
  return body.result;
}

async function main() {
  const theme = new URLSearchParams(location.search).get("theme") === "light" ? "light" : "dark";
  document.body.dataset.theme = theme;
  const html: string = await (await fetch("/widget")).text();
  // Emulate a strict host: no network, no eval, no WASM unless the host allows it.
  const csp = `default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'`;
  const iframe = document.createElement("iframe");
  iframe.setAttribute("sandbox", "allow-scripts");
  iframe.style.cssText = "width:100%;height:560px;border:1px solid #566c86;";
  document.getElementById("frame")!.appendChild(iframe);

  // Like a real host: the bridge listens BEFORE the view loads, otherwise the
  // view's ui/initialize request is lost.
  const bridge = new AppBridge(
    null,
    { name: "proczoo-testhost", version: "0.0.0" },
    { serverTools: {}, logging: {}, message: { text: {} } },
    { hostContext: { theme, platform: "desktop", displayMode: "inline" } },
  );
  bridge.oncalltool = async (params) => {
    log(`widget → tools/call ${params.name}`);
    return rpc("tools/call", params);
  };
  bridge.onmessage = async ({ content }) => {
    log(`widget → ui/message: ${JSON.stringify(content).slice(0, 200)}`);
    return {};
  };
  bridge.onloggingmessage = (p) => log(`widget log: ${JSON.stringify(p.data).slice(0, 200)}`);
  bridge.oninitialized = async () => {
    log("widget initialized; calling show_zoo");
    const result = await rpc("tools/call", { name: "show_zoo", arguments: {} });
    await bridge.sendToolResult(result);
  };
  await bridge.connect(new PostMessageTransport(iframe.contentWindow!, iframe.contentWindow!));
  iframe.srcdoc = html.replace("<head>", `<head><meta http-equiv="Content-Security-Policy" content="${csp}">`);
  log("bridge connected");
}

main().catch((e) => log(`host error: ${e}`));
