import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInThisContext } from "node:vm";

const tabLayoutSource = readFileSync(new URL("../desktop/src/webview/tab_layout.js", import.meta.url), "utf8");
const createTabLayout = runInThisContext(`${tabLayoutSource}\ncreateTabLayout;`);

test("single tab cannot split and same-group drag uses the requested insertion point", () => {
  const layout = createTabLayout();
  layout.open("调试");
  assert.equal(layout.canMove("调试", 1), false);
  assert.equal(layout.move("调试", 1), false);
  layout.open("规则");
  layout.open("历史");
  assert.equal(layout.move("历史", 0, "规则"), true);
  assert.deepEqual(layout.groups, [{tabs: ["调试", "历史", "规则"], active: "历史"}]);
  assert.equal(layout.move("历史", 0, "规则"), false);
});

test("moving the last tab merges into the destination in its insertion order", () => {
  const layout = createTabLayout();
  layout.open("调试");
  layout.open("规则");
  layout.open("历史");
  assert.equal(layout.move("规则", 1), true);
  assert.equal(layout.move("历史", 1), true);
  assert.equal(layout.focused, 1);
  assert.equal(layout.move("调试", 1, "规则"), true);
  assert.deepEqual(layout.groups, [{tabs: ["调试", "规则", "历史"], active: "调试"}]);
  assert.equal(layout.focused, 0);

  assert.equal(layout.move("规则", 1), true);
  assert.equal(layout.move("规则", 0), true);
  assert.deepEqual(layout.groups, [{tabs: ["调试", "历史", "规则"], active: "规则"}]);
});

test("selecting an open tab focuses its group and closing its last tab keeps the other group", () => {
  const layout = createTabLayout();
  layout.open("调试");
  layout.open("规则");
  layout.move("规则", 1);
  layout.open("历史", 0);
  layout.open("规则");
  assert.equal(layout.focused, 1);
  assert.equal(layout.close("规则"), true);
  assert.deepEqual(layout.groups, [{tabs: ["调试", "历史"], active: "历史"}]);
  assert.equal(layout.focused, 0);
});

test("background opening and a no-op move preserve both active tabs and the focused pane", () => {
  const layout = createTabLayout();
  layout.open("调试", 0, {activate: false});
  layout.open("规则", 0, {activate: false});
  layout.move("规则", 1);
  layout.open("历史", 0, {activate: false});
  layout.open("调试", 1, {activate: false});
  assert.equal(layout.move("历史", 0), false);
  assert.deepEqual(layout.groups, [
    {tabs: ["调试", "历史"], active: "调试"},
    {tabs: ["规则"], active: "规则"},
  ]);
  assert.equal(layout.focused, 1);
});
