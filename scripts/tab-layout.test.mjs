import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext, runInThisContext } from "node:vm";

const tabLayoutSource = readFileSync(new URL("../desktop/src/webview/tab_layout.js", import.meta.url), "utf8");
const createTabLayout = runInThisContext(`${tabLayoutSource}\ncreateTabLayout;`);

test("creating a rule puts it to the right and keeps its capture visible", () => {
  const placeRulesBesideCapture = runInThisContext("placeRulesBesideCapture;");
  const layout = createTabLayout();
  layout.open("capture:default");
  placeRulesBesideCapture(layout, "capture:default", "page:rules");
  assert.deepEqual(layout.groups.map(group => group.active), ["capture:default", "page:rules"]);

  layout.open("capture:client");
  placeRulesBesideCapture(layout, "capture:client", "page:rules");
  assert.deepEqual(layout.groups, [
    {tabs: ["capture:default", "capture:client"], active: "capture:client"},
    {tabs: ["page:rules"], active: "page:rules"},
  ]);
  assert.equal(layout.focused, 1);
});

test("returning to Collections after deletion preserves the other pane's active tab", () => {
  const showCollectionOverview = runInThisContext("showCollectionOverview;");
  const layout = createTabLayout();
  layout.open("capture:default");
  layout.open("page:collections", 0, {activate: false});
  layout.open("collection:deleted");
  layout.select("capture:default");
  layout.move("collection:deleted", 1);

  showCollectionOverview(layout);
  layout.close("collection:deleted");
  assert.deepEqual(layout.groups, [
    {tabs: ["capture:default"], active: "capture:default"},
    {tabs: ["page:collections"], active: "page:collections"},
  ]);
  assert.equal(layout.focused, 1);
});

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

test("middle-click closes only the tab where the middle button was pressed and released", () => {
  let hit;
  const eventTarget = () => Object.assign(new EventTarget(), { closest: () => hit });
  const strip = eventTarget();
  const document = eventTarget();
  const installTabMiddleClose = runInNewContext(`${tabLayoutSource}\ninstallTabMiddleClose;`, { document });
  const closed = [];
  installTabMiddleClose(strip, id => closed.push(id));
  const first = { dataset: { tabId: "规则" } };
  const next = { dataset: { tabId: "历史" } };
  const middle = (target, type, tab) => {
    hit = tab;
    const event = Object.assign(new Event(type, { cancelable: true }), { button: 1 });
    return target.dispatchEvent(event);
  };
  assert.equal(middle(strip, "mousedown", first), false);
  middle(document, "mouseup", next);
  middle(document, "mouseup", first);
  assert.deepEqual(closed, []);
  middle(strip, "mousedown", next);
  middle(document, "mouseup", next);
  assert.deepEqual(closed, ["历史"]);
});
