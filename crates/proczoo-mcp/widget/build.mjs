// Builds the widget into ONE self-contained HTML file:
//   ../assets/zoo.html  (committed; embedded into the Rust binary)
// JS, CSS and the sprite pack are inlined. No CDN, no network.
// src/generated/pack.json comes from Rust (proczoo-stage), so widget and
// terminal draw from the same assets.
import { build } from "esbuild";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const result = await build({
  entryPoints: [join(here, "src", "main.ts")],
  bundle: true,
  format: "iife",
  target: "es2020",
  minify: true,
  legalComments: "none",
  write: false,
  logLevel: "warning",
  loader: { ".json": "json" },
});
// Inline scripts must not contain a literal closing script tag.
const js = result.outputFiles[0].text.replaceAll("</script", "<\\/script");
const template = readFileSync(join(here, "src", "template.html"), "utf8");
const html = template.replace("/*__SCRIPT__*/", () => js);
const outDir = join(here, "..", "assets");
mkdirSync(outDir, { recursive: true });
const out = join(outDir, "zoo.html");
writeFileSync(out, html);
console.log(`wrote ${out} (${(html.length / 1024).toFixed(1)} KiB)`);
