import { expect, it, vi } from "vitest";
import { createApp, h, type Component } from "vue";
import VirtualList from "../src/components/VirtualList.vue";
import { locale } from "../src/i18n";

async function render(total: number) {
  locale.value = "en";
  const host = document.createElement("div");
  const load = async (offset: number, limit: number) => ({
    total,
    rows: Array.from({ length: Math.min(limit, total - offset) }, (_, i) => ({ name: `row ${offset + i}` })),
  });
  const app = createApp(() =>
    h(VirtualList as Component, { load, emptyText: "" }, {
      row: ({ row }: { row: { name: string } }) => row.name,
    }),
  );
  app.mount(host);
  await vi.waitFor(() => expect(host.textContent).toContain("row 0"));
  const text = host.textContent;
  app.unmount();
  return text;
}

it("says so when a list is cut off, even if it normally shows no count", async () => {
  expect(await render(10_001)).toContain("10,001 results, showing the first 10,000");
  expect(await render(10_000)).not.toContain("results");
});
