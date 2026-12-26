import { describe, expect, it } from "vitest";
import { moveAccount, validateAccountName } from "./validate";
import type { Account } from "./types";
const mk = (id: string, name: string): Account => ({ id, name, note: "", color: "#000", group: "", tags: [], openMode: "embedded", proxyUrl: "", windowBounds: null, createdAt: 0, lastOpenedAt: null });
describe("validateAccountName", () => {
  it("rejects empty and duplicate names", () => {
    expect(validateAccountName("  ", [])).toBe("empty");
    expect(validateAccountName("Pengu", [mk("1", "pengu")])).toBe("duplicate");
    expect(validateAccountName("Pengu", [mk("1", "Pengu")], "1")).toBeNull();
    expect(validateAccountName("MoMo", [mk("1", "Pengu")])).toBeNull();
  });
});
describe("moveAccount", () => {
  it("reorders and clamps at edges", () => {
    const list = [mk("1", "a"), mk("2", "b"), mk("3", "c")];
    expect(moveAccount(list, "2", -1).map((a) => a.id)).toEqual(["2", "1", "3"]);
    expect(moveAccount(list, "1", -1).map((a) => a.id)).toEqual(["1", "2", "3"]);
    expect(moveAccount(list, "3", 1).map((a) => a.id)).toEqual(["1", "2", "3"]);
  });
});
