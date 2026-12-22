import { expect, it } from "vitest";
import type { MapNode } from "../src/api";
import { cellAt, layout, squarify, type Rect } from "../src/treemap";

const area = { x: 10, y: 20, width: 600, height: 400 };
const surface = (rect: Rect) => rect.width * rect.height;

function overlaps(a: Rect, b: Rect) {
  const slack = 1e-6;
  return (
    a.x + a.width > b.x + slack &&
    b.x + b.width > a.x + slack &&
    a.y + a.height > b.y + slack &&
    b.y + b.height > a.y + slack
  );
}

it("gives every size its share of the area without overlaps", () => {
  for (const sizes of [[1], [5, 5], [6, 6, 4, 3, 2, 2, 1], [1e12, 3, 1], Array(300).fill(7)]) {
    const rects = squarify(sizes, area);
    const total = sizes.reduce((a: number, b: number) => a + b, 0);
    expect(rects).toHaveLength(sizes.length);
    rects.forEach((rect, i) => {
      expect(surface(rect) / surface(area)).toBeCloseTo(sizes[i] / total, 6);
      expect(rect.x).toBeGreaterThanOrEqual(area.x - 1e-6);
      expect(rect.x + rect.width).toBeLessThanOrEqual(area.x + area.width + 1e-6);
      expect(rect.y + rect.height).toBeLessThanOrEqual(area.y + area.height + 1e-6);
      expect(rects.slice(i + 1).some((other) => overlaps(rect, other))).toBe(false);
    });
  }
});

it("keeps rectangles close to squares", () => {
  const ratios = squarify([6, 6, 4, 3, 2, 2, 1], area).map(({ width, height }) =>
    Math.max(width / height, height / width),
  );
  expect(Math.max(...ratios)).toBeLessThan(3);
});

const node = (id: number, parent: number, bytes: number, kind: MapNode["kind"]): MapNode => ({
  id,
  parent,
  name: `n${id}`,
  kind,
  bytes,
  count: 0,
  moved: false,
});

it("puts contents inside their folder and finds the innermost cell", () => {
  const nodes = [
    node(0, 0, 100, "folder"),
    node(1, 0, 80, "folder"),
    node(2, 0, 20, "media"),
    node(3, 1, 50, "archive"),
    node(4, 1, 30, "other"),
  ];
  const cells = layout(nodes, 500, 300);
  const at = (id: number) => cells.find((cell) => cell.node.id === id)!;
  expect(cells).toHaveLength(4);
  for (const inner of [at(3), at(4)]) {
    expect(inner.x).toBeGreaterThan(at(1).x);
    expect(inner.y).toBeGreaterThan(at(1).y);
    expect(inner.x + inner.width).toBeLessThan(at(1).x + at(1).width);
    expect(inner.y + inner.height).toBeLessThan(at(1).y + at(1).height);
  }
  expect(cellAt(cells, at(3).x + 5, at(3).y + 5)?.node.id).toBe(3);
  // The name of the folder belongs to the folder.
  expect(cellAt(cells, at(1).x + 5, at(1).y + 5)?.node.id).toBe(1);
  expect(cellAt(cells, 900, 5)).toBeUndefined();
});

it("copes with no space and with tiny items", () => {
  const nodes = [node(0, 0, 1e9, "folder"), node(1, 0, 1e9 - 1, "folder"), node(2, 0, 1, "other")];
  expect(layout(nodes, 0, 0)).toEqual([]);
  expect(layout(nodes, 300, 200).map((cell) => cell.node.id)).toEqual([1]);
  expect(layout([nodes[0]!], 300, 200)).toEqual([]);
});
