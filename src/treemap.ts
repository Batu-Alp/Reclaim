// Layout of the treemap. No drawing here, so it can be tested alone.
import type { MapNode } from "./api";

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Cell extends Rect {
  node: MapNode;
  /** Shows its name above its contents. */
  hasHeader: boolean;
  /** Its contents have cells of their own and cover it, apart from the header. */
  isOpen: boolean;
}

export const HEADER_HEIGHT = 20;
const PADDING = 3;
/** Anything smaller cannot be seen or pointed at. */
const MIN_SIDE = 2;

/**
 * Splits `area` into one rectangle per size, as close to squares as possible.
 * `sizes` must be positive and sorted from large to small.
 */
export function squarify(sizes: number[], area: Rect): Rect[] {
  const result: Rect[] = [];
  const free = { ...area };
  let remaining = sizes.reduce((sum, size) => sum + size, 0);
  let start = 0;
  while (start < sizes.length) {
    const side = Math.min(free.width, free.height);
    const scale = (free.width * free.height) / remaining;
    // The longest side ratio in a strip that holds these sizes.
    const worst = (sum: number, largest: number, smallest: number) => {
      const depth = (sum * scale) / side;
      const ratio = (size: number) => (size * scale) / depth / depth;
      return Math.max(ratio(largest), 1 / ratio(smallest));
    };
    const largest = sizes[start]!;
    let sum = largest;
    let end = start + 1;
    while (
      end < sizes.length &&
      worst(sum + sizes[end]!, largest, sizes[end]!) <= worst(sum, largest, sizes[end - 1]!)
    ) {
      sum += sizes[end]!;
      end += 1;
    }

    const isColumn = free.width >= free.height;
    const depth = (isColumn ? free.width : free.height) * (sum / remaining);
    let offset = 0;
    for (const size of sizes.slice(start, end)) {
      const length = side * (size / sum);
      result.push(
        isColumn
          ? { x: free.x, y: free.y + offset, width: depth, height: length }
          : { x: free.x + offset, y: free.y, width: length, height: depth },
      );
      offset += length;
    }
    if (isColumn) {
      free.x += depth;
      free.width -= depth;
    } else {
      free.y += depth;
      free.height -= depth;
    }
    remaining -= sum;
    start = end;
  }
  return result;
}

/** Every cell comes after the folder that contains it. */
export function layout(nodes: MapNode[], width: number, height: number): Cell[] {
  const contents = new Map<number, number[]>();
  for (let i = 1; i < nodes.length; i++) {
    const siblings = contents.get(nodes[i]!.parent);
    if (siblings) siblings.push(i);
    else contents.set(nodes[i]!.parent, [i]);
  }

  const cells: Cell[] = [];
  const place = (folder: number, area: Rect) => {
    const inside = [...(contents.get(folder) ?? [])];
    // The rest of a folder comes last, but can be larger than what is shown.
    inside.sort((a, b) => nodes[b]!.bytes - nodes[a]!.bytes);
    const rects = squarify(
      inside.map((i) => nodes[i]!.bytes),
      area,
    );
    inside.forEach((i, position) => {
      const rect = rects[position]!;
      if (!(rect.width >= MIN_SIDE && rect.height >= MIN_SIDE)) return;
      const hasContents = contents.has(i);
      const hasHeader = hasContents && rect.width >= 60 && rect.height >= HEADER_HEIGHT + 24;
      // Frames without a name would only look like clutter.
      const inner = hasHeader
        ? {
            x: rect.x + PADDING,
            y: rect.y + HEADER_HEIGHT,
            width: rect.width - 2 * PADDING,
            height: rect.height - HEADER_HEIGHT - PADDING,
          }
        : rect;
      const isOpen = hasContents && inner.width >= 8 && inner.height >= 8;
      cells.push({ ...rect, node: nodes[i]!, hasHeader, isOpen });
      if (isOpen) place(i, inner);
    });
  };
  if (width > 0 && height > 0) place(0, { x: 0, y: 0, width, height });
  return cells;
}

/** The innermost cell at a point. */
export function cellAt(cells: Cell[], x: number, y: number): Cell | undefined {
  return cells.findLast(
    (cell) =>
      x >= cell.x && x < cell.x + cell.width && y >= cell.y && y < cell.y + cell.height,
  );
}
