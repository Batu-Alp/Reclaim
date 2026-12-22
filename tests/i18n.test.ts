import { beforeEach, describe, expect, it } from "vitest";
import { formatDate, formatSize, locale, t } from "../src/i18n";
import { messages, type MessageKey } from "../src/messages";

beforeEach(() => {
  locale.value = "en";
});

describe("messages", () => {
  it("use the same placeholders in both languages", () => {
    const placeholders = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort();
    for (const key of Object.keys(messages.en) as MessageKey[]) {
      expect(placeholders(messages.tr[key]), key).toEqual(placeholders(messages.en[key]));
    }
  });

  it("fill in values", () => {
    expect(t("scan.title", { path: "C:\\" })).toBe("Scanning C:\\");
    locale.value = "tr";
    expect(t("scan.title", { path: "C:\\" })).toBe("C:\\ taranıyor");
  });
});

describe("formatSize", () => {
  it.each([
    [0, "0 B"],
    [1023, "1,023 B"],
    [1024, "1.0 KB"],
    [1024 ** 2 - 1, "1.0 MB"],
    [1.5 * 1024 ** 3, "1.5 GB"],
    [5000 * 1024 ** 4, "5,000.0 TB"],
  ])("%d bytes", (bytes, expected) => expect(formatSize(bytes)).toBe(expected));

  it("follows the language", () => {
    locale.value = "tr";
    expect(formatSize(1.5 * 1024 ** 3)).toBe("1,5 GB");
  });
});

it("hides dates that were never set", () => {
  expect(formatDate(-11_644_473_600_000)).toBe("–");
  expect(formatDate(Date.UTC(2024, 4, 5, 12))).toBe("May 5, 2024");
});
