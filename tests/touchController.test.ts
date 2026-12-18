import assert from "node:assert/strict";
import test from "node:test";
import { commitLayout, defaultLayout, redoLayout, undoLayout, type LayoutHistory } from "../src/config/touchController.ts";

const start: LayoutHistory = { past: [], current: defaultLayout(), future: [] };
const faded = (opacity: number) => ({ ...defaultLayout(), opacity });

test("one slider drag is one undo step, and undo returns the exact original", () => {
  let history = start;
  for (const opacity of [70, 65, 60]) history = commitLayout(history, faded(opacity), "opacity");
  assert.equal(history.past.length, 1);
  const undone = undoLayout(history);
  assert.equal(undone.current, start.current);
  assert.equal(redoLayout(undone).current.opacity, 60);
});

test("a change after undo starts a new step and drops redo", () => {
  const undone = undoLayout(commitLayout(start, faded(50), "opacity"));
  const next = commitLayout(undone, faded(40), "opacity");
  assert.equal(next.past.length, 1);
  assert.equal(next.future.length, 0);
  assert.equal(undoLayout(start).current, start.current);
});
