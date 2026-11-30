// Loader for a snippet preview page. Data is in #ayn-data:
//   { entry: "<file key>", files: { "<file key>": "<source>" }, detail: bool }
// File keys are project-relative paths without a leading "./" or "src/",
// e.g. "components/motion/number-ticker.tsx".
//
// Each module is compiled with Sucrase (TypeScript + JSX, automatic runtime)
// and turned into a blob URL. Imports are rewritten:
//   @/x, ~/x      -> a saved snippet file at that path; @/lib/utils falls back
//                    to a built-in cn(); anything else missing becomes a
//                    labelled placeholder component
//   ./x, ../x     -> sibling files of the importing file
//   react*        -> the import map (one shared React)
//   other bare    -> esm.sh, with React external so every package shares it
//   *.css         -> ignored
import { transform } from "https://esm.sh/sucrase@3.35.0?bundle";
import { createElement, Component } from "react";
import { createRoot } from "react-dom/client";

const data = JSON.parse(document.getElementById("ayn-data").textContent);
const files = data.files;
const EXTS = ["", ".tsx", ".ts", ".jsx", ".js", "/index.tsx", "/index.ts", "/index.jsx", "/index.js"];
const BUILTIN = {
  "lib/utils":
    'import { clsx } from "clsx"; import { twMerge } from "tailwind-merge";\n' +
    "export function cn(...inputs) { return twMerge(clsx(inputs)); }\n",
};

const norm = (p) => p.replace(/\\/g, "/").replace(/^\.\//, "").replace(/^src\//, "");
const dirname = (p) => (p.lastIndexOf("/") < 0 ? "" : p.slice(0, p.lastIndexOf("/")));
function join(dir, rel) {
  const parts = dir ? dir.split("/") : [];
  for (const seg of rel.split("/")) {
    if (seg === "..") parts.pop();
    else if (seg !== "." && seg !== "") parts.push(seg);
  }
  return parts.join("/");
}
function find(base) {
  for (const ext of EXTS) {
    const key = norm(base + ext);
    if (key in files) return key;
  }
  return null;
}
const blob = (code) => URL.createObjectURL(new Blob([code], { type: "text/javascript" }));

// Names the importer expects from `spec`, so a placeholder can export them.
function importedNames(src, spec) {
  const esc = spec.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
  const names = new Set();
  let hasDefault = false;
  const re = new RegExp(`import\\s+([^'";]+?)\\s+from\\s*['"]${esc}['"]`, "g");
  for (const m of src.matchAll(re)) {
    let clause = m[1].trim();
    const braces = clause.match(/\{([^}]*)\}/);
    if (braces) {
      for (const part of braces[1].split(",")) {
        const name = part.trim().replace(/^type\s+/, "").split(/\s+as\s+/)[0].trim();
        if (name) names.add(name);
      }
      clause = clause.replace(braces[0], "");
    }
    if (clause.replace(/[,\s]/g, "") && !clause.includes("*")) hasDefault = true;
  }
  return { names: [...names], hasDefault };
}

function placeholder(spec, src) {
  const { names, hasDefault } = importedNames(src, spec);
  const make = (label) =>
    `(props) => createElement("div", { style: { padding: "6px 10px", border: "1px dashed #888", ` +
    `borderRadius: 8, font: "12px ui-monospace, monospace", color: "#888" } }, ` +
    `createElement("span", { style: { opacity: 0.8 } }, ${JSON.stringify("Missing " + label + " from " + spec)}), ` +
    `props.children ? createElement("span", { style: { marginLeft: 8 } }, props.children) : null)`;
  let code = 'import { createElement } from "react";\n';
  for (const n of names) {
    code += /^[A-Z]/.test(n) ? `export const ${n} = ${make(n)};\n` : `export const ${n} = (...a) => a.filter(Boolean).join(" ");\n`;
  }
  if (hasDefault) code += `export default ${make("default export")};\n`;
  return code;
}

const cache = new Map();
function load(key, code) {
  if (!cache.has(key)) cache.set(key, compile(key, code));
  return cache.get(key);
}

async function compile(key, code) {
  const out = transform(code, {
    transforms: ["typescript", "jsx"],
    jsxRuntime: "automatic",
    production: true,
    filePath: key,
  }).code;
  const re = /(\bfrom\s*|\bimport\s*\(\s*|\bimport\s+)(['"])([^'"]+)\2/g;
  const specs = new Set([...out.matchAll(re)].map((m) => m[3]));
  const urls = new Map();
  await Promise.all([...specs].map(async (s) => urls.set(s, await resolve(s, key, code))));
  return blob(out.replace(re, (_, pre, q, s) => `${pre}${q}${urls.get(s)}${q}`));
}

async function resolve(spec, from, src) {
  if (/\.(css|scss|sass|less)$/.test(spec)) return blob("");
  if (spec.startsWith("@/") || spec.startsWith("~/")) {
    const base = spec.slice(2);
    const key = find(base);
    if (key) return load(key, files[key]);
    const bare = norm(base).replace(/\.(t|j)sx?$/, "");
    if (BUILTIN[bare]) return load("builtin:" + bare, BUILTIN[bare]);
    return blob(placeholder(spec, src));
  }
  if (spec.startsWith(".")) {
    const key = find(join(dirname(from), spec));
    return key ? load(key, files[key]) : blob(placeholder(spec, src));
  }
  if (/^(https?:|blob:|data:)/.test(spec)) return spec;
  if (/^react(-dom)?(\/|$)/.test(spec)) return spec;
  return `https://esm.sh/${spec}?external=react,react-dom`;
}

// ---- render -------------------------------------------------------------

const root = createRoot(document.getElementById("root"));
const status = document.getElementById("ayn-status");
// Diagnostics go to the app's stderr (it prints "log:" messages).
const log = (m) => window.ipc?.postMessage("log:" + m);
function fail(message) {
  status.textContent = String(message);
  status.hidden = false;
  log("error: " + message);
}
window.addEventListener("error", (e) => fail(e.message));
const consoleError = console.error.bind(console);
console.error = (...args) => {
  log("console.error: " + args.map((a) => (a?.stack ?? String(a))).join(" ").slice(0, 600));
  consoleError(...args);
};
window.addEventListener("unhandledrejection", (e) => fail(e.reason?.message ?? e.reason));

class Boundary extends Component {
  constructor(p) { super(p); this.state = { error: null }; }
  static getDerivedStateFromError(error) { return { error }; }
  render() {
    if (this.state.error) {
      return createElement("pre", { className: "ayn-error" }, String(this.state.error.message ?? this.state.error));
    }
    return this.props.children;
  }
}

function pick(mod) {
  const fns = Object.entries(mod).filter(([, v]) => typeof v === "function");
  return (
    fns.find(([n]) => /(Preview|Demo|Example|Usage)$/.test(n))?.[1] ??
    (typeof mod.default === "function" ? mod.default : null) ??
    fns.find(([n]) => /^[A-Z]/.test(n))?.[1] ??
    null
  );
}

let Entry = null;
let generation = 0;
function mount() {
  generation += 1;
  root.render(createElement(Boundary, { key: generation }, createElement(Entry)));
}

try {
  const mod = await import(await load(data.entry, files[data.entry]));
  Entry = pick(mod);
  if (!Entry) fail("No component to render: export a component (a name ending in Preview or Demo is picked first).");
  else mount();
} catch (e) {
  fail(e?.message ?? e);
}

// ---- controls -------------------------------------------------------------

document.getElementById("ayn-theme").onclick = () => {
  document.documentElement.classList.toggle("dark");
};
const replay = document.getElementById("ayn-replay");
const expand = document.getElementById("ayn-expand");
if (data.detail) {
  replay.hidden = false;
  expand.hidden = false;
  replay.onclick = () => Entry && mount();
  expand.onclick = () => window.ipc?.postMessage("expand");
}
