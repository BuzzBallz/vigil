// Tests for scripts/completion-check.mjs. Run: node --test scripts/completion-check.test.mjs
import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import process from "node:process";
import { after, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { globToRegExp, run } from "./completion-check.mjs";

const SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), "completion-check.mjs");
const made = [];

after(() => {
  for (const dir of made) rmSync(dir, { recursive: true, force: true });
});

/** Build a temporary tree: `files` maps a relative path to its text, `plan` is the plan object or raw string. */
function tree(files, plan) {
  const root = mkdtempSync(path.join(tmpdir(), "completion-check-"));
  made.push(root);
  const put = (rel, text) => {
    mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
    writeFileSync(path.join(root, rel), text);
  };
  for (const [rel, text] of Object.entries(files)) put(rel, text);
  if (plan !== undefined)
    put("docs/plan.json", typeof plan === "string" ? plan : JSON.stringify(plan));
  return root;
}

const item = (id, over = {}) => ({
  id,
  title: `title ${id}`,
  lane: "A",
  gate: "G1",
  built: [],
  proven: [],
  ...over,
});
const planOf = (...items) => ({ version: 1, items });

/** Evaluate a single check by wrapping it in a one-item plan; returns whether the item closed and why not. */
function checkOne(files, check, list = "built") {
  const root = tree(files, planOf(item("T1", { [list]: [check] })));
  const result = run(["--json"], { root });
  const parsed = JSON.parse(result.stdout);
  return {
    code: result.code,
    closed: parsed.items[0].closed,
    reasons: parsed.items[0].failing.map((f) => f.reason),
  };
}

describe("file check", () => {
  test("passes on a non-empty file", () => {
    assert.equal(checkOne({ "a/b.rs": "fn main() {}" }, { file: "a/b.rs" }).closed, true);
  });
  test("fails on a missing file", () => {
    const r = checkOne({}, { file: "a/b.rs" });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /file missing: a\/b\.rs/);
  });
  test("fails on an empty file", () => {
    const r = checkOne({ "a/b.rs": "" }, { file: "a/b.rs" });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /empty/);
  });
  test("fails when the path is a directory", () => {
    const r = checkOne({ "a/b.rs/c": "x" }, { file: "a/b.rs" });
    assert.equal(r.closed, false);
  });
});

describe("glob check", () => {
  const files = {
    "tests/a.rs": "x",
    "tests/b.rs": "x",
    "tests/sub/c.rs": "x",
    "tests/notes.md": "x",
  };
  test("passes when enough files match", () => {
    assert.equal(checkOne(files, { glob: "tests/*.rs", min: 2 }).closed, true);
  });
  test("fails below min and says how many matched", () => {
    const r = checkOne(files, { glob: "tests/*.rs", min: 3 });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /matches 2 file\(s\), needs at least 3/);
  });
  test("* does not cross a directory boundary", () => {
    assert.equal(checkOne(files, { glob: "tests/*.rs", min: 3 }).closed, false);
    assert.equal(checkOne(files, { glob: "tests/*/*.rs", min: 1 }).closed, true);
  });
  test("** crosses directories", () => {
    assert.equal(checkOne(files, { glob: "tests/**/*.rs", min: 3 }).closed, true);
    assert.equal(checkOne(files, { glob: "tests/**", min: 4 }).closed, true);
  });
  test("**/ also matches zero directories", () => {
    assert.equal(
      checkOne({ "app/borrow/page.tsx": "x" }, { glob: "app/**/borrow/**", min: 1 }).closed,
      true,
    );
    assert.equal(
      checkOne({ "app/src/deep/borrow/page.tsx": "x" }, { glob: "app/**/borrow/**", min: 1 })
        .closed,
      true,
    );
    assert.equal(
      checkOne({ "app/src/lend/page.tsx": "x" }, { glob: "app/**/borrow/**", min: 1 }).closed,
      false,
    );
  });
  test("a trailing /** needs at least one file under the directory", () => {
    assert.equal(
      checkOne({ "evidence/weekend-1/x.png": "x" }, { glob: "evidence/weekend-*/**", min: 1 })
        .closed,
      true,
    );
    assert.equal(
      checkOne({ "evidence/weekend-1": "x" }, { glob: "evidence/weekend-*/**", min: 1 }).closed,
      false,
    );
    assert.equal(
      checkOne({ "evidence/night-1/x.png": "x" }, { glob: "evidence/weekend-*/**", min: 1 }).closed,
      false,
    );
  });
  test("regular expression characters in a pattern are literal", () => {
    assert.equal(globToRegExp("a.b+c.json").test("aXb+c.json"), false);
    assert.equal(globToRegExp("a.b+c.json").test("a.b+c.json"), true);
  });
  test("node_modules and target are never matched", () => {
    const r = checkOne(
      { "node_modules/x/a.rs": "x", "target/debug/a.rs": "x" },
      { glob: "**/*.rs", min: 1 },
    );
    assert.equal(r.closed, false);
  });
});

describe("contains check", () => {
  test("passes when the text is there", () => {
    assert.equal(
      checkOne(
        { "i.json": '{"ix":["set_hedge_floor"]}' },
        { contains: "i.json", text: "set_hedge_floor" },
      ).closed,
      true,
    );
  });
  test("fails when the text is absent", () => {
    const r = checkOne({ "i.json": "{}" }, { contains: "i.json", text: "set_hedge_floor" });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /does not contain "set_hedge_floor"/);
  });
  test("fails when the file is missing", () => {
    const r = checkOne({}, { contains: "i.json", text: "x" });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /file missing/);
  });
});

describe("json check", () => {
  const doc = JSON.stringify({
    a: { b: 3, "c/d": true, "e~f": "x" },
    list: [{ k: "v" }],
    nothing: null,
  });
  const files = { "d.json": doc };
  test("equals passes and fails", () => {
    assert.equal(checkOne(files, { json: "d.json", pointer: "/a/b", equals: 3 }).closed, true);
    const r = checkOne(files, { json: "d.json", pointer: "/a/b", equals: 4 });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /is 3, expected 4/);
  });
  test("equals compares objects and null deeply", () => {
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/list/0", equals: { k: "v" } }).closed,
      true,
    );
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/nothing", equals: null }).closed,
      true,
    );
  });
  test("pointer escapes and array indexes", () => {
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/a/c~1d", equals: true }).closed,
      true,
    );
    assert.equal(checkOne(files, { json: "d.json", pointer: "/a/e~0f", equals: "x" }).closed, true);
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/list/0/k", equals: "v" }).closed,
      true,
    );
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/list/1", exists: true }).closed,
      false,
    );
  });
  test("exists true and false", () => {
    assert.equal(checkOne(files, { json: "d.json", pointer: "/a/b", exists: true }).closed, true);
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/a/zzz", exists: true }).closed,
      false,
    );
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/a/zzz", exists: false }).closed,
      true,
    );
    assert.equal(checkOne(files, { json: "d.json", pointer: "/a/b", exists: false }).closed, false);
    assert.equal(
      checkOne(files, { json: "d.json", pointer: "/nothing", exists: true }).closed,
      true,
    );
  });
  test("equals on a missing value fails", () => {
    const r = checkOne(files, { json: "d.json", pointer: "/zzz", equals: 1 });
    assert.equal(r.closed, false);
    assert.match(r.reasons[0], /no value at \/zzz/);
  });
  test("missing or invalid JSON file fails", () => {
    assert.match(
      checkOne({}, { json: "d.json", pointer: "/a", exists: true }).reasons[0],
      /file missing/,
    );
    assert.match(
      checkOne({ "d.json": "{oops" }, { json: "d.json", pointer: "/a", exists: true }).reasons[0],
      /cannot read d\.json as JSON/,
    );
  });
});

describe("manual check", () => {
  test("is open until done is true", () => {
    const open = checkOne({}, { manual: "video recorded", done: false }, "proven");
    assert.equal(open.closed, false);
    assert.match(open.reasons[0], /video recorded/);
    assert.equal(checkOne({}, { manual: "video recorded", done: true }, "proven").closed, true);
  });
});

describe("items and exit code", () => {
  test("an item closes only when built and proven both pass", () => {
    const plan = planOf(
      item("A1", { built: [{ file: "src.rs" }], proven: [{ file: "test.rs" }] }),
      item("A2", { built: [{ file: "src.rs" }], proven: [{ file: "absent.rs" }] }),
      item("A3", { built: [{ file: "absent.rs" }], proven: [{ file: "test.rs" }] }),
      item("A4", {
        built: [{ file: "src.rs" }, { file: "absent.rs" }],
        proven: [{ file: "test.rs" }],
      }),
    );
    const root = tree({ "src.rs": "x", "test.rs": "x" }, plan);
    const out = JSON.parse(run(["--json"], { root }).stdout);
    assert.deepEqual(
      out.items.map((i) => [i.id, i.closed]),
      [
        ["A1", true],
        ["A2", false],
        ["A3", false],
        ["A4", false],
      ],
    );
    assert.equal(out.items[1].failing[0].list, "proven");
    assert.equal(out.items[2].failing[0].list, "built");
  });

  test("exit 0 when everything is closed and no marker is left", () => {
    const root = tree(
      { "src.rs": "x", "README.md": "clean\n" },
      planOf(item("A1", { built: [{ file: "src.rs" }] })),
    );
    const r = run([], { root });
    assert.equal(r.code, 0);
    assert.match(r.stdout, /^CLOSED\s+A1\s+title A1\s+\[G1\]/m);
    assert.match(r.stdout, /COMPLETE/);
  });

  test("exit 1 while an item is open, with the failing check in plain words", () => {
    const root = tree({}, planOf(item("A1", { built: [{ file: "src.rs" }] })));
    const r = run([], { root });
    assert.equal(r.code, 1);
    assert.match(r.stdout, /^OPEN\s+A1\s+title A1/m);
    assert.match(r.stdout, /built: file missing: src\.rs/);
    assert.match(r.stdout, /INCOMPLETE/);
  });

  test("the summary counts closed over total by lane and by gate", () => {
    const plan = planOf(
      item("A1", { lane: "A", gate: "G1", built: [{ file: "x" }] }),
      item("A2", { lane: "A", gate: "G2", built: [{ file: "nope" }] }),
      item("B1", { lane: "B", gate: "G2", built: [{ file: "x" }] }),
    );
    const root = tree({ x: "x" }, plan);
    const out = JSON.parse(run(["--json"], { root }).stdout);
    assert.deepEqual(out.summary.byLane, {
      A: { closed: 1, total: 2 },
      B: { closed: 1, total: 1 },
    });
    assert.deepEqual(out.summary.byGate, {
      G1: { closed: 1, total: 1 },
      G2: { closed: 1, total: 2 },
    });
    assert.equal(out.summary.open, 1);
  });

  test("runs without writing anything in the tree", () => {
    const root = tree({ "README.md": "x" }, planOf(item("A1", { built: [{ file: "nope" }] })));
    const snapshot = () =>
      readdirSync(root, { recursive: true })
        .map((f) => `${f}:${statSync(path.join(root, f)).mtimeMs}`)
        .sort();
    const before = snapshot();
    run([], { root });
    run(["--json"], { root });
    assert.deepEqual(snapshot(), before);
  });
});

describe("marker scan", () => {
  const closedPlan = planOf(item("A1", { built: [{ file: "x" }] }));

  test("finds a marker and reports file and line", () => {
    const root = tree(
      { x: "x", "README.md": "line one\nline two\nfix this TODO now\n" },
      closedPlan,
    );
    const r = run(["--json"], { root });
    const out = JSON.parse(r.stdout);
    assert.equal(r.code, 1, "a marker alone makes the exit code 1");
    assert.equal(out.summary.open, 0);
    assert.equal(out.markers.length, 1);
    assert.equal(out.markers[0].file, "README.md");
    assert.equal(out.markers[0].line, 3);
    assert.equal(out.markers[0].marker, "TODO");
    assert.match(run([], { root }).stdout, /README\.md:3\s+TODO/);
  });

  test("detects every marker in every scanned location", () => {
    const root = tree(
      {
        x: "x",
        "README.md": "FIXME here\n",
        "docs/guide.md": "a\nTBD\n",
        "docs/deep/er/notes.md": "XXX\n",
        "app/src/page.tsx": "// TODO\n",
        "app/public/robots.txt": "Lorem Ipsum dolor\n",
        "paper/main.tex": "\\section{TBD}\n",
      },
      closedPlan,
    );
    const hits = JSON.parse(run(["--json"], { root }).stdout)
      .markers.map((m) => `${m.file}:${m.line}:${m.marker}`)
      .sort();
    assert.deepEqual(hits, [
      "README.md:1:FIXME",
      "app/public/robots.txt:1:lorem ipsum",
      "app/src/page.tsx:1:TODO",
      "docs/deep/er/notes.md:1:XXX",
      "docs/guide.md:2:TBD",
      "paper/main.tex:1:TBD",
    ]);
  });

  test("lorem ipsum is case-insensitive, the other markers are not", () => {
    const root = tree(
      { x: "x", "README.md": "LOREM IPSUM\nlorem ipsum\ntodo fixme tbd xxx\n" },
      closedPlan,
    );
    const hits = JSON.parse(run(["--json"], { root }).stdout).markers;
    assert.deepEqual(
      hits.map((m) => [m.line, m.marker]),
      [
        [1, "lorem ipsum"],
        [2, "lorem ipsum"],
      ],
    );
  });

  test("a marker inside a code span is still a hit", () => {
    const root = tree({ x: "x", "docs/a.md": "we removed the `TODO` markers\n" }, closedPlan);
    assert.equal(JSON.parse(run(["--json"], { root }).stdout).markers.length, 1);
  });

  test("two markers on one line give two hits on that line", () => {
    const root = tree({ x: "x", "README.md": "TODO and FIXME\n" }, closedPlan);
    const hits = JSON.parse(run(["--json"], { root }).stdout).markers;
    assert.deepEqual(
      hits.map((m) => [m.line, m.marker]),
      [
        [1, "TODO"],
        [1, "FIXME"],
      ],
    );
  });

  test("excluded and out-of-scope files are not scanned", () => {
    const root = tree(
      {
        x: "x",
        "docs/notes.txt": "TODO not markdown\n",
        "risk/README.md": "TODO not an audience path\n",
        "app/node_modules/pkg/index.js": "TODO\n",
        "app/target/out.txt": "TODO\n",
        "app/.venv/lib.py": "TODO\n",
        "docs/node_modules/m.md": "TODO\n",
        "paper/draft.md": "TODO not tex\n",
        "scripts/completion-check.mjs": "TODO\n",
      },
      { version: 1, items: [item("A1", { built: [{ file: "x" }] })] },
    );
    // docs/plan.json is written by tree() and contains no marker, so add one to prove it is excluded.
    writeFileSync(
      path.join(root, "docs/plan.json"),
      JSON.stringify(
        planOf(item("A1", { title: "TODO in the plan itself", built: [{ file: "x" }] })),
      ),
    );
    const r = run(["--json"], { root });
    assert.deepEqual(JSON.parse(r.stdout).markers, []);
    assert.equal(r.code, 0);
  });

  test("binary files under app are skipped", () => {
    const root = tree({ x: "x" }, closedPlan);
    writeFileSync(path.join(root, "blob.bin"), Buffer.from([0, 1, 2]));
    mkdirSync(path.join(root, "app"), { recursive: true });
    writeFileSync(
      path.join(root, "app/image.dat"),
      Buffer.concat([Buffer.from([0, 0]), Buffer.from("TODO")]),
    );
    writeFileSync(path.join(root, "app/logo.png"), "TODO");
    assert.deepEqual(JSON.parse(run(["--json"], { root }).stdout).markers, []);
  });
});

describe("malformed plan gives exit 2", () => {
  const bad = (plan, pattern, label) =>
    test(label, () => {
      const root = tree({}, plan);
      const r = run([], { root });
      assert.equal(r.code, 2);
      assert.equal(r.stdout, "");
      assert.match(r.stderr, pattern);
    });

  test("missing plan file", () => {
    const root = tree({});
    const r = run([], { root });
    assert.equal(r.code, 2);
    assert.match(r.stderr, /cannot read docs\/plan\.json/);
  });
  bad("{not json", /not valid JSON/, "invalid JSON");
  bad("[]", /"items" array/, "a top-level array");
  bad({ items: [] }, /no item/, "no item");
  bad(
    planOf(item("A1", { lane: "C", built: [{ file: "x" }] })),
    /item A1: "lane" must be "A" or "B"/,
    "bad lane",
  );
  bad(planOf(item("A1", { gate: "", built: [{ file: "x" }] })), /"gate"/, "empty gate");
  bad(planOf(item("A1", { title: 5, built: [{ file: "x" }] })), /"title"/, "non-string title");
  bad(
    planOf(item("A1", { built: [{ file: "x" }] }), item("A1", { built: [{ file: "x" }] })),
    /duplicate id/,
    "duplicate id",
  );
  bad(planOf(item("A1")), /no check/, "an item with no check");
  bad(planOf(item("A1", { built: "x" })), /"built" must be an array/, "built is not an array");
  bad(planOf(item("A1", { built: [{ nope: "x" }] })), /exactly one of/, "unknown check type");
  bad(
    planOf(item("A1", { built: [{ file: "x", glob: "y" }] })),
    /found file, glob/,
    "two check types at once",
  );
  bad(planOf(item("A1", { built: [{ file: "x", min: 2 }] })), /unknown key "min"/, "a stray key");
  bad(planOf(item("A1", { built: [{ glob: "x/*" }] })), /needs "min"/, "glob without min");
  bad(
    planOf(item("A1", { built: [{ glob: "x/*", min: 0 }] })),
    /"min" must be an integer/,
    "glob min zero",
  );
  bad(
    planOf(item("A1", { built: [{ contains: "x" }] })),
    /non-empty "text"/,
    "contains without text",
  );
  bad(
    planOf(item("A1", { built: [{ json: "x.json", pointer: "a" }] })),
    /JSON pointer/,
    "bad pointer",
  );
  bad(
    planOf(item("A1", { built: [{ json: "x.json", pointer: "/a" }] })),
    /exactly one of "equals" or "exists"/,
    "json without equals or exists",
  );
  bad(
    planOf(item("A1", { built: [{ json: "x.json", pointer: "/a", exists: "yes" }] })),
    /"exists" must be true or false/,
    "json exists not boolean",
  );
  bad(planOf(item("A1", { built: [{ manual: "x" }] })), /"done"/, "manual without done");
  bad(
    planOf(item("A1", { built: [{ manual: "x", done: "no" }] })),
    /"done"/,
    "manual done not boolean",
  );
  bad(planOf(item("A1", { built: [{ file: "/etc/passwd" }] })), /relative/, "absolute path");
  bad(
    planOf(item("A1", { built: [{ file: "../outside" }] })),
    /leave the repository root/,
    "path escaping the root",
  );
});

describe("options", () => {
  const plan = planOf(
    item("A1", { lane: "A", gate: "G1", built: [{ file: "ok" }] }),
    item("A2", { lane: "A", gate: "G5", built: [{ file: "missing" }] }),
    item("B1", { lane: "B", gate: "G5", built: [{ file: "ok" }] }),
    item("B2", { lane: "B", gate: "G7", built: [{ file: "missing" }] }),
  );
  const root = () => tree({ ok: "x" }, plan);
  const ids = (r) => JSON.parse(r.stdout).items.map((i) => i.id);

  test("--json is parseable and carries the exit code, summary, items and markers", () => {
    const r = run(["--json"], { root: root() });
    const out = JSON.parse(r.stdout);
    assert.equal(r.code, 1);
    assert.equal(out.exitCode, 1);
    assert.equal(out.summary.total, 4);
    assert.equal(out.summary.complete, false);
    assert.deepEqual(out.markers, []);
    assert.deepEqual(
      out.items.map((i) => i.id),
      ["A1", "A2", "B1", "B2"],
    );
  });

  test("--lane keeps one lane", () => {
    assert.deepEqual(ids(run(["--json", "--lane", "B"], { root: root() })), ["B1", "B2"]);
    assert.deepEqual(ids(run(["--json", "--lane=a"], { root: root() })), ["A1", "A2"]);
  });

  test("--gate keeps one gate", () => {
    assert.deepEqual(ids(run(["--json", "--gate", "G5"], { root: root() })), ["A2", "B1"]);
    assert.deepEqual(ids(run(["--json", "--gate", "g5"], { root: root() })), ["A2", "B1"]);
  });

  test("--lane and --gate combine, and the exit code follows the selection", () => {
    const r = run(["--json", "--lane", "B", "--gate", "G5"], { root: root() });
    assert.deepEqual(ids(r), ["B1"]);
    assert.equal(r.code, 0);
    assert.equal(run(["--lane", "A", "--gate", "G5"], { root: root() }).code, 1);
  });

  test("--only-open hides closed items but the summary still counts them", () => {
    const r = run(["--json", "--only-open"], { root: root() });
    const out = JSON.parse(r.stdout);
    assert.deepEqual(
      out.items.map((i) => i.id),
      ["A2", "B2"],
    );
    assert.equal(out.summary.total, 4);
    assert.equal(out.summary.closed, 2);
    const text = run(["--only-open"], { root: root() }).stdout;
    assert.doesNotMatch(text, /CLOSED\s+A1/);
    assert.match(text, /OPEN\s+A2/);
    assert.match(text, /2 closed \/ 4 total, 2 open/);
  });

  test("a filter that matches nothing is an error, not a pass", () => {
    const r = run(["--gate", "G9"], { root: root() });
    assert.equal(r.code, 2);
    assert.match(r.stderr, /no plan item matches/);
  });

  test("bad options give exit 2", () => {
    assert.equal(run(["--lane", "C"], { root: root() }).code, 2);
    assert.equal(run(["--lane"], { root: root() }).code, 2);
    assert.equal(run(["--nope"], { root: root() }).code, 2);
  });

  test("runs as a script and finds the tree from --root", () => {
    const dir = root();
    const r = spawnSync(process.execPath, [SCRIPT, "--root", dir, "--only-open"], {
      encoding: "utf8",
    });
    assert.equal(r.status, 1);
    assert.match(r.stdout, /OPEN\s+A2/);
    const bad = spawnSync(process.execPath, [SCRIPT, "--root", tree({}, "{")], {
      encoding: "utf8",
    });
    assert.equal(bad.status, 2);
    assert.match(bad.stderr, /malformed plan/);
  });
});
