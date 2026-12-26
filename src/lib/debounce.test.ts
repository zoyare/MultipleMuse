import { afterEach, describe, expect, it, vi } from "vitest";
import { createDebouncer } from "./debounce";
import { cleanQuotaText, isQuotaRefreshing, parseQuotaStatus } from "./quota";

afterEach(() => vi.useRealTimers());

describe("createDebouncer (slider commits)", () => {
  it("a drag burst commits once with the last value", () => {
    vi.useFakeTimers();
    const commit = vi.fn();
    const d = createDebouncer<number>(commit, 300);
    for (let v = 40; v <= 90; v += 5) d.schedule(v / 100);
    expect(commit).not.toHaveBeenCalled();
    vi.advanceTimersByTime(300);
    expect(commit).toHaveBeenCalledTimes(1);
    expect(commit).toHaveBeenCalledWith(0.9);
  });
  it("flush commits immediately (pointer-up), cancel drops", () => {
    vi.useFakeTimers();
    const commit = vi.fn();
    const d = createDebouncer<number>(commit, 300);
    d.schedule(0.5);
    d.flush();
    expect(commit).toHaveBeenCalledWith(0.5);
    d.schedule(0.6);
    d.cancel();
    vi.advanceTimersByTime(1000);
    expect(commit).toHaveBeenCalledTimes(1);
  });
});

describe("cleanQuotaText (sidebar never shows raw chat text)", () => {
  it("keeps normalized fragments", () => {
    expect(cleanQuotaText("重置：2027年1月1日 18:22")).toBe("重置：2027年1月1日 18:22");
    expect(cleanQuotaText("额外额度剩余 40亿词元")).toBe("额外额度剩余 40亿词元");
  });
  it("rejects legacy assistant-message snippets", () => {
    expect(cleanQuotaText(
      "助手消息：Pengu 说要做一个三个账号的额度页、每小时自动更新，想让我回传这个账号的周额度已用/剩余百分比、重置时间、额外额度和查询时间。",
    )).toBeNull();
    expect(cleanQuotaText("助手消息：好，我会把额度回传给 Pengu")).toBeNull();
    expect(cleanQuotaText(null)).toBeNull();
    expect(cleanQuotaText("重置时间")).toBeNull();
  });
});

describe("quota refresh status", () => {
  it("parses reason@attempt and refreshing state", () => {
    expect(parseQuotaStatus("refreshing@12345")).toEqual({ reason: "refreshing", at: 12345 });
    expect(parseQuotaStatus("api-no-hit@999")).toEqual({ reason: "api-no-hit", at: 999 });
    expect(parseQuotaStatus(undefined)).toEqual({ reason: "", at: null });
    expect(isQuotaRefreshing("refreshing@1")).toBe(true);
    expect(isQuotaRefreshing("ok@1")).toBe(false);
  });
});
