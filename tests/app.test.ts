import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createApp, type App as VueApp } from "vue";
import App from "../src/App.vue";
import { installMock } from "../src/dev/mock";
import { initSettings, settings } from "../src/settings";

let app: VueApp;
let host: HTMLElement;
let calls: string[];
let savedSettings: ReturnType<typeof installMock>["savedSettings"];

const text = () => host.textContent ?? "";
const see = (expected: string) => vi.waitFor(() => expect(text()).toContain(expected));

function button(label: string): HTMLButtonElement {
  const found = [...host.querySelectorAll("button")].find(
    (b) => b.textContent?.trim() === label || b.getAttribute("aria-label") === label,
  );
  if (!found) throw new Error(`no button "${label}" in: ${text()}`);
  return found;
}

const rowNames = () =>
  [...host.querySelectorAll(".folder-name, .file-name")].map((e) => e.textContent?.trim());

function choose(name: string, value: string) {
  const select = host.querySelector<HTMLSelectElement>(`select[name=${name}]`)!;
  select.value = value;
  select.dispatchEvent(new Event("change"));
}

function start(scanMs = 20) {
  ({ calls, savedSettings } = installMock(scanMs));
  app = createApp(App);
  app.mount(host);
}

async function openResults() {
  start();
  await see("Archive");
  button("Scan C:\\").click();
  await see("New scan");
  await see("Program Files");
}

beforeEach(() => {
  settings.value = { language: "en", theme: "system" };
  host = document.body.appendChild(document.createElement("div"));
});

afterEach(() => {
  app.unmount();
  host.remove();
  clearMocks();
});

it("scans a drive and shows the largest folder first", async () => {
  await openResults();
  expect(rowNames()[0]).toBe("Program Files");
  expect(text()).toContain("Windows reports 224.0 GB used");
  expect(text()).toContain("System Volume InformationNot fully scanned–");
});

it("opens a folder and goes back through the trail", async () => {
  await openResults();
  button("Users").click();
  await see("Videos");
  button("Videos").click();
  await see("holiday-2023.mp4");
  button("C:\\").click();
  await see("pagefile.sys");
  expect(text()).not.toContain("holiday-2023.mp4");
});

it("filters files and explains an empty result", async () => {
  await openResults();
  button("Largest files").click();
  await see("holiday-2023.mp4");
  choose("category", "video");
  await vi.waitFor(() => expect(rowNames()).toEqual(["holiday-2023.mp4", "birthday.mov"]));
  choose("age", "over1Year");
  await vi.waitFor(() => expect(rowNames()).toEqual(["holiday-2023.mp4"]));

  // Filters survive switching tabs.
  button("Folders").click();
  await see("Program Files");
  button("Largest files").click();
  await vi.waitFor(() => expect(rowNames()).toEqual(["holiday-2023.mp4"]));
  expect(host.querySelector<HTMLSelectElement>("select[name=age]")!.value).toBe("over1Year");

  choose("category", "audio");
  await see("Nothing matches these filters.");
  button("Clear filters").click();
  await see("system.dat");
});

it("reverses the order when a column is clicked twice", async () => {
  await openResults();
  button("Name").click();
  await vi.waitFor(() => expect(rowNames()[0]).toBe("Documents and Settings"));
  button("Name").click();
  await vi.waitFor(() => expect(rowNames()[0]).toBe("pagefile.sys"));
});

it("keeps the sort order of each tab separate", async () => {
  await openResults();
  button("Name").click();
  await vi.waitFor(() => expect(rowNames()[0]).toBe("Documents and Settings"));
  button("Largest files").click();
  await vi.waitFor(() => expect(rowNames()[0]).toBe("system.dat"));
  button("Folders").click();
  await vi.waitFor(() => expect(rowNames()[0]).toBe("Documents and Settings"));
});

it("renders only part of a long list", async () => {
  await openResults();
  button("Largest files").click();
  await see("holiday-2023.mp4");
  await see("results");
  expect(host.querySelectorAll(".viewport li").length).toBeLessThan(40);
});

it("lists what could not be scanned", async () => {
  await openResults();
  button("Could not be scanned (2)").click();
  await see("Access denied");
  await see("Windows error 5");
});

it("returns to the start without an error after cancelling", async () => {
  start(5000);
  await see("Archive");
  button("Scan C:\\").click();
  await see("Scanning C:\\");
  button("Cancel").click();
  await vi.waitFor(() => expect(text()).toContain("What is taking up space?"));
  expect(calls).toContain("cancel_scan");
  expect(host.querySelector("[role=alert]")).toBeNull();
});

function pick(name: string, value: string) {
  host.querySelector<HTMLInputElement>(`input[name=${name}][value=${value}]`)!.click();
}

it("changes language and theme at once and remembers them", async () => {
  await openResults();
  button("Settings").click();
  await see("Theme");
  pick("language", "tr");
  await see("Tema");
  pick("theme", "dark");
  await vi.waitFor(() => expect(savedSettings()).toEqual({ language: "tr", theme: "dark" }));
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(document.documentElement.lang).toBe("tr");

  // The results behind the dialog are still there.
  button("Tamam").click();
  await vi.waitFor(() => expect(host.querySelector("dialog")).toBeNull());
  expect(text()).toContain("Program Files");

  settings.value = { language: "en", theme: "system" };
  await initSettings();
  expect(settings.value).toEqual({ language: "tr", theme: "dark" });
});

it("follows the system language until one is chosen", async () => {
  const language = vi.spyOn(navigator, "language", "get").mockReturnValue("tr-TR");
  settings.value = { language: null, theme: "system" };
  start();
  await see("Alanı ne kaplıyor?");
  language.mockRestore();
});

it("explains suggestions and keeps them open when switching tabs", async () => {
  await openResults();
  button("Suggestions").click();
  await see("Browser cache");
  const headings = [...host.querySelectorAll(".suggestions h2")].map((h) => h.textContent);
  expect(headings).toEqual(["Safe", "Your call", "Don't touch"]);
  // Only what Reclaim can delete counts as space to free.
  expect(host.querySelector(".yourCall .group-size")?.textContent).toContain("Can free 8.9 GB");
  expect(host.querySelector(".dontTouch .group-size")).toBeNull();
  expect(host.querySelector(".dontTouch")?.textContent).toContain("Uses 38.0 GB");
  expect(host.querySelectorAll(".suggestions input")).toHaveLength(0);

  host.querySelector("details")!.open = true;
  button("Folders").click();
  await see("Program Files");
  button("Suggestions").click();
  await see("Browser cache");
  expect(host.querySelector("details")!.open).toBe(true);
  expect(calls.filter((call) => call === "load_suggestions")).toHaveLength(1);

  button("Open app settings").click();
  expect(calls).toContain("open_windows_setting");
});

it("shows the Windows theme until one is picked", async () => {
  start();
  button("Settings").click();
  await see("Theme");
  const radios = [...host.querySelectorAll<HTMLInputElement>("input[name=theme]")];
  expect(radios.map((radio) => radio.value)).toEqual(["light", "dark"]);
  const checked = radios.find((radio) => radio.checked)!;
  expect(settings.value.theme).toBe("system");
  // Picking the one that is already shown makes it a choice.
  checked.click();
  await vi.waitFor(() => expect(savedSettings().theme).toBe(checked.value));
});
