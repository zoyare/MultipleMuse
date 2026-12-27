import { describe, expect, it } from "vitest";
import { alertText, dismissAlert, upsertAlert, type NewMessageAlert } from "./newMessage";

const a = (accountId: string, count: number): NewMessageAlert => ({
  accountId, accountName: accountId, count,
});

describe("new-message banner list (v0.12.3)", () => {
  it("one banner per account, latest count wins, newest first", () => {
    let alerts = upsertAlert([], a("pengu", 1));
    alerts = upsertAlert(alerts, a("momo", 2));
    alerts = upsertAlert(alerts, a("pengu", 5));
    expect(alerts).toEqual([a("pengu", 5), a("momo", 2)]);
  });

  it("dismiss removes only that account", () => {
    const alerts = [a("pengu", 1), a("momo", 2)];
    expect(dismissAlert(alerts, "pengu")).toEqual([a("momo", 2)]);
    expect(dismissAlert(alerts, "nobody")).toEqual(alerts);
  });

  it("badge-only count 1 is not stated as an exact number", () => {
    const tpl = { one: "{name} 有新消息", many: "{name} 有 {n} 条未读消息" };
    expect(alertText(a("Pengu", 1), tpl)).toBe("Pengu 有新消息");
    expect(alertText(a("Pengu", 3), tpl)).toBe("Pengu 有 3 条未读消息");
  });
});
