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
let lastExcluded: ReturnType<typeof installMock>["lastExcluded"];

const defaults = { language: null, theme: "system", snow: false, excluded: [] } as const;
const english = { ...defaults, language: "en", excluded: [] } as const;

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
  ({ calls, savedSettings, lastExcluded } = installMock(scanMs));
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
  settings.value = { ...english, excluded: [] };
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
  expect(text()).toContain("Windows reports 114.0 GB used");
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
  await vi.waitFor(() => expect(savedSettings()).toMatchObject({ language: "tr", theme: "dark" }));
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(document.documentElement.lang).toBe("tr");

  // The results behind the dialog are still there.
  button("Tamam").click();
  await vi.waitFor(() => expect(host.querySelector("dialog")).toBeNull());
  expect(text()).toContain("Program Files");

  settings.value = { ...english, excluded: [] };
  await initSettings();
  expect(settings.value).toMatchObject({ language: "tr", theme: "dark" });
});

it("follows the system language until one is chosen", async () => {
  const language = vi.spyOn(navigator, "language", "get").mockReturnValue("tr-TR");
  settings.value = { ...defaults, excluded: [] };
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
  expect(host.querySelectorAll(".dontTouch input")).toHaveLength(0);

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

const checkboxes = () => [...host.querySelectorAll<HTMLInputElement>("input[type=checkbox]")];

function check(name: string) {
  const box = checkboxes().find((b) => b.getAttribute("aria-label") === `Select ${name}`);
  if (!box) throw new Error(`no checkbox for ${name}`);
  box.click();
}

async function openDownloads() {
  await openResults();
  button("Users").click();
  await see("Downloads");
  button("Downloads").click();
  await see("setup.exe");
}

it("never preselects anything and offers no checkbox for protected items", async () => {
  await openResults();
  expect(checkboxes()).toHaveLength(0);
  expect(host.querySelectorAll(".lock")).toHaveLength(rowNames().length);
  button("Suggestions").click();
  await see("Browser cache");
  expect(checkboxes().length).toBeGreaterThan(0);
  expect(checkboxes().every((box) => !box.checked)).toBe(true);
  expect(host.querySelectorAll(".dontTouch input")).toHaveLength(0);
  expect(host.querySelector(".selection-bar")).toBeNull();
});

it("moves nothing until the review is confirmed", async () => {
  await openDownloads();
  check("setup.exe");
  await see("1 selected");
  expect(calls).not.toContain("prepare_deletion");
  button("Review and delete…").click();
  await see("Move these to the Recycle Bin?");
  await see("C:\\Users\\Downloads\\setup.exe");
  // Not part of the suggestions shown in this fake scan.
  expect(text()).toContain("Reclaim cannot tell what they are for");
  button("Cancel").click();
  await vi.waitFor(() => expect(host.querySelector("dialog")).toBeNull());
  expect(calls).not.toContain("start_deletion");
  expect(text()).toContain("1 selected");
});

it("shows moved and freed space separately and says what stayed", async () => {
  await openDownloads();
  check("setup.exe");
  check("photos-backup.zip");
  await see("2 selected");
  button("Review and delete…").click();
  await vi.waitFor(() => expect(button("Move to Recycle Bin").disabled).toBe(false));
  button("Move to Recycle Bin").click();
  await see("Moved to the Recycle Bin");
  const totals = [...host.querySelectorAll(".totals dd")].map((e) => e.textContent);
  expect(totals).toEqual(["240.0 MB", "0 B"]);
  expect(text()).toContain("Left in place: 1");
  expect(text()).toContain("In use by a program");
  expect(calls.filter((call) => call === "start_deletion")).toHaveLength(1);
  button("Open Recycle Bin").click();
  expect(calls.at(-1)).toBe("open_windows_setting");

  button("Done").click();
  await see("In the Recycle Bin");
  expect(host.querySelector(".selection-bar")).toBeNull();
  expect(checkboxes().map((b) => b.getAttribute("aria-label"))).not.toContain("Select setup.exe");

  button("History").click();
  await see("In use by a program");
  expect(host.querySelectorAll(".history li")).toHaveLength(2);
  button("Open Recycle Bin").click();
  expect(calls.at(-1)).toBe("open_windows_setting");
  // Coming back from the bin shows what is in it now.
  window.dispatchEvent(new Event("focus"));
  expect(calls.at(-1)).toBe("load_history");
});

it("keeps the dialog open until the move has finished", async () => {
  await openDownloads();
  check("photos-backup.zip");
  await see("1 selected");
  button("Review and delete…").click();
  await vi.waitFor(() => expect(button("Move to Recycle Bin").disabled).toBe(false));
  const dialog = host.querySelector("dialog")!;
  button("Move to Recycle Bin").click();
  dialog.close();
  expect(dialog.open).toBe(true);
  await see("Moved to the Recycle Bin");
});

it("opens folders by clicking on the map", async () => {
  // The test browser has no layout, so the map gets its size from here.
  const observe = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private callback: (entries: object[]) => void) {}
      observe(element: Element) {
        observe(element);
        this.callback([{ contentRect: { width: 800, height: 400 } }]);
      }
      disconnect() {}
    },
  );
  await openResults();
  button("Map").click();
  await vi.waitFor(() => expect(host.querySelector(".map canvas")).not.toBeNull());
  await vi.waitFor(() => expect(calls).toContain("treemap"));
  const canvas = host.querySelector(".map canvas")!;
  const send = (type: string) => {
    const event = new MouseEvent(type, { bubbles: true });
    Object.defineProperties(event, { offsetX: { value: 40 }, offsetY: { value: 8 } });
    canvas.dispatchEvent(event);
  };
  // The largest folder is always at the top left.
  await vi.waitFor(() => {
    send("pointermove");
    expect(host.querySelector(".tooltip")).not.toBeNull();
  });
  await see("Click to open Program Files");
  expect(host.querySelector(".tooltip")!.textContent).toContain("38.0 GB");
  send("click");
  await vi.waitFor(() => expect(host.querySelectorAll(".trail li")).toHaveLength(2));
  await see("Nothing in here takes up space.");

  // Nothing can be selected for deletion here, and the list opens the same folder.
  expect(checkboxes()).toHaveLength(0);
  button("List").click();
  await see("This folder is empty");
  vi.unstubAllGlobals();
});

it("leaves excluded folders out of the next scan", async () => {
  start();
  button("Settings").click();
  await see("Excluded folders");
  button("Add folder…").click();
  await vi.waitFor(() => expect(savedSettings().excluded).toEqual(["C:\\Users"]));
  // Adding it again changes nothing.
  button("Add folder…").click();
  await vi.waitFor(() => expect(calls.filter((c) => c === "pick_folder")).toHaveLength(2));
  expect(host.querySelectorAll(".excluded li")).toHaveLength(1);
  button("Done").click();
  button("Scan C:\\").click();
  await see("Excluded folders not included here: 1");
  expect(text()).toContain("in the folders you excluded");
  expect(lastExcluded()).toEqual(["C:\\Users"]);

  button("Settings").click();
  await vi.waitFor(() => expect(host.querySelector(".excluded")).not.toBeNull());
  button("Remove C:\\Users").click();
  await vi.waitFor(() => expect(savedSettings().excluded).toEqual([]));
});

const press = (key: string, init: KeyboardEventInit = {}, target: EventTarget = window) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
};
const scans = () => calls.filter((command) => command === "start_scan").length;

it("searches by name from the keyboard and keeps the text per tab", async () => {
  await openResults();
  expect(press("f", { ctrlKey: true }).defaultPrevented).toBe(true);
  const field = () => host.querySelector<HTMLInputElement>("input[name=name]")!;
  await vi.waitFor(() => expect(document.activeElement).toBe(field()));
  field().value = " BIRTH ";
  field().dispatchEvent(new Event("input"));
  await vi.waitFor(() => expect(rowNames()).toEqual(["birthday.mov"]));
  button("Largest folders").click();
  await vi.waitFor(() => expect(rowNames()).toContain("Videos"));
  expect(field().value).toBe("");
  button("Largest files").click();
  await vi.waitFor(() => expect(field().value).toBe("BIRTH"));
  button("Clear filters").click();
  await vi.waitFor(() => expect(rowNames().length).toBeGreaterThan(1));
});

it("does not carry unfinished typing over to another tab", async () => {
  await openResults();
  button("Largest files").click();
  await vi.waitFor(() => expect(host.querySelector("input[name=name]")).not.toBeNull());
  const field = host.querySelector<HTMLInputElement>("input[name=name]")!;
  field.value = "birth";
  field.dispatchEvent(new Event("input"));
  button("Largest folders").click();
  await new Promise((resolve) => setTimeout(resolve, 300));
  expect(rowNames()).toContain("Videos");
});

it("scans the same place again with the button and F5, but not behind a dialog", async () => {
  await openResults();
  button("Scan again").click();
  await see("Scanning C:\\");
  // While scanning, F5 must still not reload the page.
  expect(press("F5").defaultPrevented).toBe(true);
  await see("New scan");
  expect(scans()).toBe(2);
  press("F5");
  await see("Scanning C:\\");
  await see("New scan");
  expect(scans()).toBe(3);
  button("Settings").click();
  await see("Reclaim 0.1.0");
  expect(press("F5").defaultPrevented).toBe(true);
  expect(scans()).toBe(3);
});

it("goes up one folder with Backspace, but not while typing", async () => {
  await openResults();
  button("Users").click();
  await see("Downloads");
  press("Backspace");
  await see("Program Files");
  press("Backspace");
  press("f", { ctrlKey: true });
  await vi.waitFor(() => expect(host.querySelector("input[name=name]")).not.toBeNull());
  press("Backspace", {}, host.querySelector("input[name=name]")!);
  expect(host.querySelector("input[name=name]")).not.toBeNull();
});

it("snows only when it is turned on", async () => {
  // happy-dom has no canvas drawing.
  vi.stubGlobal("Path2D", class { moveTo() {} lineTo() {} });
  start();
  expect(host.querySelector(".snow")).toBeNull();
  button("Settings").click();
  await see("Snowfall");
  host.querySelector<HTMLInputElement>("input[name=snow]")!.click();
  await vi.waitFor(() => expect(host.querySelector(".snow")).not.toBeNull());
  await vi.waitFor(() => expect(savedSettings().snow).toBe(true));
  host.querySelector<HTMLElement>(".snow-setting")!.click();
  await vi.waitFor(() => expect(host.querySelector(".snow")).toBeNull());
});
