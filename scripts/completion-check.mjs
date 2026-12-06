#!/usr/bin/env node
// Completion check: compares the plan (docs/plan.json) with the tree.
//
// A green test suite says nothing about what was planned and never written.
// This script reads every plan item, evaluates its `built` checks (does the code
// exist?) and its `proven` checks (has it been run and left a receipt?), and
// exits non-zero while anything is open. Run it by hand, never in CI: it is red
// by design for most of the project's life.
//
// Usage: node scripts/completion-check.mjs [--json] [--lane A|B] [--gate G5] [--only-open]
//
// Exit codes: 0 everything closed and no marker, 1 something open or a marker
// found, 2 malformed plan file or bad command line.
//
// No dependency, no network, no write.

import { readFileSync, readdirSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const DEFAULT_ROOT = path.resolve(path.dirname(SCRIPT_PATH), "..");

const PLAN_FILE = "docs/plan.json";
// Build output is not something the audience reads: .next carries the TODOs of bundled dependencies.
const SKIP_DIRS = new Set(["node_modules", "target", ".venv", ".git", "__pycache__", ".next"]);
// Files never scanned for markers (relative to the root, posix separators).
const MARKER_EXCLUDED_FILES = new Set([
  PLAN_FILE,
  "scripts/completion-check.mjs",
  "scripts/completion-check.test.mjs",
]);
const BINARY_EXTENSIONS = new Set([
  ".png",
  ".jpg",
  ".jpeg",
  ".gif",
  ".webp",
  ".avif",
  ".ico",
  ".bmp",
  ".tiff",
  ".woff",
  ".woff2",
  ".ttf",
  ".otf",
  ".eot",
  ".pdf",
  ".zip",
  ".gz",
  ".tgz",
  ".tar",
  ".7z",
  ".mp4",
  ".mov",
  ".webm",
  ".mp3",
  ".wav",
  ".ogg",
  ".wasm",
  ".so",
  ".dylib",
  ".node",
  ".bin",
]);

// Plain substring markers, case-sensitive, except lorem ipsum.
export const MARKERS = [
  { name: "TODO", pattern: /TODO/ },
  { name: "FIXME", pattern: /FIXME/ },
  { name: "TBD", pattern: /TBD/ },
  { name: "XXX", pattern: /XXX/ },
  { name: "lorem ipsum", pattern: /lorem ipsum/i },
];

const CHECK_KEYS = {
  file: ["file"],
  glob: ["glob", "min"],
  contains: ["contains", "text"],
  json: ["json", "pointer", "equals", "exists"],
  manual: ["manual", "done"],
};

export class PlanError extends Error {
  constructor(message) {
    super(message);
    this.name = "PlanError";
  }
}

// ---------------------------------------------------------------- plan loading

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateRelativePath(value, where, what) {
  if (typeof value !== "string" || value.trim() === "") {
    throw new PlanError(`${where}: ${what} must be a non-empty string`);
  }
  if (path.isAbsolute(value) || /^[A-Za-z]:/.test(value) || value.includes("\\")) {
    throw new PlanError(
      `${where}: ${what} "${value}" must be relative to the repository root, with "/" separators`,
    );
  }
  if (value.split("/").includes("..")) {
    throw new PlanError(`${where}: ${what} "${value}" must not leave the repository root`);
  }
}

function validateCheck(check, where) {
  if (!isPlainObject(check)) {
    throw new PlanError(`${where}: a check must be an object`);
  }
  const types = Object.keys(CHECK_KEYS).filter((type) => type in check);
  if (types.length !== 1) {
    throw new PlanError(
      `${where}: a check needs exactly one of ${Object.keys(CHECK_KEYS)
        .map((k) => `"${k}"`)
        .join(", ")}` + (types.length > 1 ? ` (found ${types.join(", ")})` : ""),
    );
  }
  const type = types[0];
  for (const key of Object.keys(check)) {
    if (!CHECK_KEYS[type].includes(key)) {
      throw new PlanError(`${where}: unknown key "${key}" in a "${type}" check`);
    }
  }
  switch (type) {
    case "file":
      validateRelativePath(check.file, where, '"file"');
      break;
    case "glob":
      validateRelativePath(check.glob, where, '"glob"');
      if (!("min" in check)) {
        throw new PlanError(`${where}: a "glob" check needs "min"`);
      }
      if (!Number.isInteger(check.min) || check.min < 1) {
        throw new PlanError(`${where}: "min" must be an integer of at least 1`);
      }
      break;
    case "contains":
      validateRelativePath(check.contains, where, '"contains"');
      if (typeof check.text !== "string" || check.text === "") {
        throw new PlanError(`${where}: a "contains" check needs a non-empty "text"`);
      }
      break;
    case "json": {
      validateRelativePath(check.json, where, '"json"');
      if (
        typeof check.pointer !== "string" ||
        (check.pointer !== "" && !check.pointer.startsWith("/"))
      ) {
        throw new PlanError(`${where}: "pointer" must be a JSON pointer such as "/a/b"`);
      }
      const hasEquals = "equals" in check;
      const hasExists = "exists" in check;
      if (hasEquals === hasExists) {
        throw new PlanError(`${where}: a "json" check needs exactly one of "equals" or "exists"`);
      }
      if (hasExists && typeof check.exists !== "boolean") {
        throw new PlanError(`${where}: "exists" must be true or false`);
      }
      break;
    }
    case "manual":
      if (typeof check.manual !== "string" || check.manual.trim() === "") {
        throw new PlanError(`${where}: a "manual" check needs a description`);
      }
      if (!("done" in check) || typeof check.done !== "boolean") {
        throw new PlanError(`${where}: a "manual" check needs "done": true or false`);
      }
      break;
    default:
      break;
  }
  return { type, ...check };
}

export function parsePlan(text) {
  let data;
  try {
    data = JSON.parse(text);
  } catch (error) {
    throw new PlanError(`${PLAN_FILE} is not valid JSON: ${error.message}`);
  }
  if (!isPlainObject(data) || !Array.isArray(data.items)) {
    throw new PlanError(`${PLAN_FILE} must be an object with an "items" array`);
  }
  if (data.items.length === 0) {
    throw new PlanError(`${PLAN_FILE} has no item`);
  }
  const seen = new Set();
  const items = data.items.map((raw, index) => {
    const label = isPlainObject(raw) && typeof raw.id === "string" ? raw.id : `#${index + 1}`;
    const where = `${PLAN_FILE} item ${label}`;
    if (!isPlainObject(raw)) {
      throw new PlanError(`${where}: an item must be an object`);
    }
    for (const field of ["id", "title", "gate"]) {
      if (typeof raw[field] !== "string" || raw[field].trim() === "") {
        throw new PlanError(`${where}: "${field}" must be a non-empty string`);
      }
    }
    if (raw.lane !== "A" && raw.lane !== "B") {
      throw new PlanError(`${where}: "lane" must be "A" or "B"`);
    }
    if (seen.has(raw.id)) {
      throw new PlanError(`${where}: duplicate id`);
    }
    seen.add(raw.id);
    const lists = {};
    for (const list of ["built", "proven"]) {
      const value = raw[list] ?? [];
      if (!Array.isArray(value)) {
        throw new PlanError(`${where}: "${list}" must be an array of checks`);
      }
      lists[list] = value.map((check, i) => validateCheck(check, `${where} ${list}[${i}]`));
    }
    if (lists.built.length + lists.proven.length === 0) {
      throw new PlanError(`${where}: an item with no check would be closed for free`);
    }
    return { id: raw.id, title: raw.title, lane: raw.lane, gate: raw.gate, ...lists };
  });
  return items;
}

export function loadPlan(root) {
  let text;
  try {
    text = readFileSync(path.join(root, PLAN_FILE), "utf8");
  } catch (error) {
    throw new PlanError(`cannot read ${PLAN_FILE}: ${error.code ?? error.message}`);
  }
  return parsePlan(text);
}

// ---------------------------------------------------------------- file walking

export function walkFiles(root) {
  const out = [];
  const visit = (dirRel) => {
    let entries;
    try {
      entries = readdirSync(path.join(root, dirRel), { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const rel = dirRel === "" ? entry.name : `${dirRel}/${entry.name}`;
      if (entry.isDirectory()) {
        if (!SKIP_DIRS.has(entry.name)) visit(rel);
      } else if (entry.isFile()) {
        out.push(rel);
      }
    }
  };
  visit("");
  return out.sort();
}

export function globToRegExp(pattern) {
  let re = "";
  let i = 0;
  while (i < pattern.length) {
    const c = pattern[i];
    if (c === "*") {
      if (pattern[i + 1] === "*") {
        if (pattern[i + 2] === "/") {
          re += "(?:.*/)?";
          i += 3;
        } else {
          re += ".*";
          i += 2;
        }
      } else {
        re += "[^/]*";
        i += 1;
      }
    } else if (c === "?") {
      re += "[^/]";
      i += 1;
    } else {
      re += c.replace(/[.+^${}()|[\]\\]/g, "\\$&");
      i += 1;
    }
  }
  return new RegExp(`^${re}$`);
}

// ---------------------------------------------------------------- check evaluation

function createContext(root) {
  let files = null;
  return {
    root,
    listFiles() {
      if (files === null) files = walkFiles(root);
      return files;
    },
  };
}

function resolvePointer(doc, pointer) {
  if (pointer === "") return { found: true, value: doc };
  const tokens = pointer
    .split("/")
    .slice(1)
    .map((t) => t.replace(/~1/g, "/").replace(/~0/g, "~"));
  let current = doc;
  for (const token of tokens) {
    if (Array.isArray(current)) {
      if (!/^(0|[1-9]\d*)$/.test(token) || Number(token) >= current.length) return { found: false };
      current = current[Number(token)];
    } else if (isPlainObject(current) && Object.prototype.hasOwnProperty.call(current, token)) {
      current = current[token];
    } else {
      return { found: false };
    }
  }
  return { found: true, value: current };
}

function describeValue(value) {
  const text = JSON.stringify(value);
  return text.length > 60 ? `${text.slice(0, 57)}...` : text;
}

function readJsonFile(ctx, rel) {
  const abs = path.join(ctx.root, rel);
  try {
    return { doc: JSON.parse(readFileSync(abs, "utf8")) };
  } catch (error) {
    if (error.code === "ENOENT") return { error: `file missing: ${rel}` };
    return { error: `cannot read ${rel} as JSON: ${error.message}` };
  }
}

export function evaluateCheck(check, ctx) {
  try {
    switch (check.type) {
      case "file": {
        let stat;
        try {
          stat = statSync(path.join(ctx.root, check.file));
        } catch {
          return { pass: false, reason: `file missing: ${check.file}` };
        }
        if (!stat.isFile()) return { pass: false, reason: `not a file: ${check.file}` };
        if (stat.size === 0) return { pass: false, reason: `file is empty: ${check.file}` };
        return { pass: true };
      }
      case "glob": {
        const re = globToRegExp(check.glob);
        const count = ctx.listFiles().filter((f) => re.test(f)).length;
        if (count >= check.min) return { pass: true };
        return {
          pass: false,
          reason: `glob ${check.glob} matches ${count} file(s), needs at least ${check.min}`,
        };
      }
      case "contains": {
        let content;
        try {
          content = readFileSync(path.join(ctx.root, check.contains), "utf8");
        } catch {
          return {
            pass: false,
            reason: `file missing: ${check.contains} (should contain "${check.text}")`,
          };
        }
        if (content.includes(check.text)) return { pass: true };
        return { pass: false, reason: `${check.contains} does not contain "${check.text}"` };
      }
      case "json": {
        const { doc, error } = readJsonFile(ctx, check.json);
        if (error) return { pass: false, reason: error };
        const hit = resolvePointer(doc, check.pointer);
        if ("exists" in check) {
          if (hit.found === check.exists) return { pass: true };
          return {
            pass: false,
            reason: `${check.json} ${check.pointer || "(root)"} ${check.exists ? "is missing" : "exists but should not"}`,
          };
        }
        if (!hit.found)
          return {
            pass: false,
            reason: `${check.json} has no value at ${check.pointer || "(root)"}`,
          };
        if (isDeepStrictEqual(hit.value, check.equals)) return { pass: true };
        return {
          pass: false,
          reason: `${check.json} ${check.pointer || "(root)"} is ${describeValue(hit.value)}, expected ${describeValue(check.equals)}`,
        };
      }
      case "manual":
        if (check.done === true) return { pass: true };
        return {
          pass: false,
          reason: `needs a human to confirm, then set "done": true: ${check.manual}`,
        };
      default:
        return { pass: false, reason: `unknown check type ${check.type}` };
    }
  } catch (error) {
    return { pass: false, reason: `check failed to run: ${error.message}` };
  }
}

export function evaluateItem(item, ctx) {
  const failing = [];
  for (const list of ["built", "proven"]) {
    for (const check of item[list]) {
      const result = evaluateCheck(check, ctx);
      if (!result.pass) failing.push({ list, type: check.type, reason: result.reason });
    }
  }
  return {
    id: item.id,
    title: item.title,
    lane: item.lane,
    gate: item.gate,
    closed: failing.length === 0,
    failing,
  };
}

// ---------------------------------------------------------------- marker scan

function isScannedForMarkers(rel) {
  if (MARKER_EXCLUDED_FILES.has(rel)) return false;
  if (rel === "README.md") return true;
  if (rel.startsWith("docs/")) return rel.endsWith(".md");
  if (rel.startsWith("paper/")) return rel.endsWith(".tex");
  if (rel.startsWith("app/")) return !BINARY_EXTENSIONS.has(path.extname(rel).toLowerCase());
  return false;
}

export function scanMarkers(root, files) {
  const hits = [];
  for (const rel of files.filter(isScannedForMarkers)) {
    let buffer;
    try {
      buffer = readFileSync(path.join(root, rel));
    } catch {
      continue;
    }
    if (buffer.subarray(0, 8000).includes(0)) continue; // binary
    const lines = buffer.toString("utf8").split(/\r?\n/);
    lines.forEach((line, index) => {
      for (const marker of MARKERS) {
        if (marker.pattern.test(line)) {
          const text = line.trim();
          hits.push({
            file: rel,
            line: index + 1,
            marker: marker.name,
            text: text.length > 100 ? `${text.slice(0, 97)}...` : text,
          });
        }
      }
    });
  }
  return hits;
}

// ---------------------------------------------------------------- summary and output

// G0..G9 first in numeric order, then any other label ("all", "after G9") alphabetically.
function naturalCompare(a, b) {
  const numbered = (s) => /^G\d+$/i.test(s);
  if (numbered(a) !== numbered(b)) return numbered(a) ? -1 : 1;
  return a.localeCompare(b, "en", { numeric: true });
}

function tally(results, key) {
  const map = new Map();
  for (const r of results) {
    const entry = map.get(r[key]) ?? { closed: 0, total: 0 };
    entry.total += 1;
    if (r.closed) entry.closed += 1;
    map.set(r[key], entry);
  }
  return Object.fromEntries([...map.entries()].sort(([a], [b]) => naturalCompare(a, b)));
}

const USAGE = `Usage: node scripts/completion-check.mjs [options]

Compares docs/plan.json with the tree. Exit 0 only if every item is closed and no
marker is left in a file the audience reads; 1 otherwise; 2 on a malformed plan
or bad command line.

Options:
  --json         machine-readable result on stdout
  --lane A|B     only the items of this lane
  --gate G5      only the items of this gate
  --only-open    list open items only (the summary still counts the selection)
  --root DIR     check another tree (used by the tests)
  -h, --help     this text
`;

function parseArgs(argv) {
  const opts = { json: false, lane: null, gate: null, onlyOpen: false, root: null, help: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const [flag, inline] =
      arg.startsWith("--") && arg.includes("=")
        ? [arg.slice(0, arg.indexOf("=")), arg.slice(arg.indexOf("=") + 1)]
        : [arg, undefined];
    const value = () => {
      const v = inline ?? argv[++i];
      if (v === undefined || v === "") throw new PlanError(`${flag} needs a value`);
      return v;
    };
    switch (flag) {
      case "--json":
        opts.json = true;
        break;
      case "--only-open":
        opts.onlyOpen = true;
        break;
      case "--lane": {
        const v = value().toUpperCase();
        if (v !== "A" && v !== "B") throw new PlanError("--lane must be A or B");
        opts.lane = v;
        break;
      }
      case "--gate":
        opts.gate = value();
        break;
      case "--root":
        opts.root = value();
        break;
      case "-h":
      case "--help":
        opts.help = true;
        break;
      default:
        throw new PlanError(`unknown option ${arg}`);
    }
  }
  return opts;
}

function formatTally(label, table) {
  const lines = [label];
  const width = Math.max(...Object.keys(table).map((k) => k.length));
  for (const [key, { closed, total }] of Object.entries(table)) {
    lines.push(
      `  ${key.padEnd(width)}  ${String(closed).padStart(3)} / ${String(total).padEnd(3)} closed`,
    );
  }
  return lines;
}

function renderText({ shown, summary, markers }) {
  const out = [];
  for (const r of shown) {
    out.push(`${r.closed ? "CLOSED" : "OPEN  "}  ${r.id.padEnd(4)} ${r.title}  [${r.gate}]`);
    for (const f of r.failing) out.push(`          ${f.list}: ${f.reason}`);
  }
  if (shown.length > 0) out.push("");
  out.push(`Markers in files the audience reads: ${markers.length}`);
  for (const m of markers) out.push(`  ${m.file}:${m.line}  ${m.marker}  ${m.text}`);
  out.push("");
  out.push(...formatTally("By lane:", summary.byLane));
  out.push(...formatTally("By gate:", summary.byGate));
  out.push("");
  out.push(`Items: ${summary.closed} closed / ${summary.total} total, ${summary.open} open.`);
  out.push(
    summary.complete
      ? "COMPLETE: every plan item is closed and no marker is left."
      : `INCOMPLETE: ${summary.open} open item(s), ${markers.length} marker hit(s).`,
  );
  return `${out.join("\n")}\n`;
}

// ---------------------------------------------------------------- entry point

export function run(argv, { root = DEFAULT_ROOT } = {}) {
  let opts;
  try {
    opts = parseArgs(argv);
  } catch (error) {
    return { code: 2, stdout: "", stderr: `completion-check: ${error.message}\n\n${USAGE}` };
  }
  if (opts.help) return { code: 0, stdout: USAGE, stderr: "" };

  const base = opts.root ? path.resolve(opts.root) : root;
  let items;
  try {
    items = loadPlan(base);
  } catch (error) {
    if (error instanceof PlanError) {
      return {
        code: 2,
        stdout: "",
        stderr: `completion-check: malformed plan: ${error.message}\n`,
      };
    }
    throw error;
  }

  const selected = items.filter(
    (item) =>
      (opts.lane === null || item.lane === opts.lane) &&
      (opts.gate === null || item.gate.toUpperCase() === opts.gate.toUpperCase()),
  );
  if (selected.length === 0) {
    return {
      code: 2,
      stdout: "",
      stderr: `completion-check: no plan item matches the filter (lane ${opts.lane ?? "any"}, gate ${opts.gate ?? "any"})\n`,
    };
  }

  const ctx = createContext(base);
  const results = selected.map((item) => evaluateItem(item, ctx));
  const markers = scanMarkers(base, ctx.listFiles());
  const closed = results.filter((r) => r.closed).length;
  const summary = {
    total: results.length,
    closed,
    open: results.length - closed,
    markers: markers.length,
    complete: closed === results.length && markers.length === 0,
    byLane: tally(results, "lane"),
    byGate: tally(results, "gate"),
  };
  const shown = opts.onlyOpen ? results.filter((r) => !r.closed) : results;
  const code = summary.complete ? 0 : 1;

  const stdout = opts.json
    ? `${JSON.stringify({ exitCode: code, summary, items: shown, markers }, null, 2)}\n`
    : renderText({ shown, summary, markers });
  return { code, stdout, stderr: "" };
}

function isMain() {
  try {
    return (
      process.argv[1] !== undefined && realpathSync(process.argv[1]) === realpathSync(SCRIPT_PATH)
    );
  } catch {
    return false;
  }
}

if (isMain()) {
  const result = run(process.argv.slice(2));
  if (result.stdout) process.stdout.write(result.stdout);
  if (result.stderr) process.stderr.write(result.stderr);
  process.exitCode = result.code;
}
