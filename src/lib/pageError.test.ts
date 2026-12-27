import { describe, expect, it } from "vitest";
import { classifyPage, MAX_RETRIES, RETRY_BACKOFF_SECS } from "./pageError";

describe("v0.12.3 error-page classification", () => {
  it("detects the muse.ai error page from the user screenshot", () => {
    // White page, red "!", one line 出错了, settings gear only.
    expect(classifyPage({
      text: "出错了", elementCount: 12, hasComposer: false, hasInput: false,
    })).toBe("error");
    expect(classifyPage({
      text: "Something went wrong", elementCount: 20, hasComposer: false, hasInput: false,
    })).toBe("error");
  });

  it("never triggers on a normal chat mentioning 出错了", () => {
    // Composer present is decisive, however the text reads.
    expect(classifyPage({
      text: "出错了 出错了 出错了", elementCount: 30, hasComposer: true, hasInput: false,
    })).toBe("ok");
    // Long transcript + many elements, composer momentarily absent
    // (e.g. settings view): still content, not the error page.
    expect(classifyPage({
      text: "刚才出错了，原因是代理断开。".repeat(30),
      elementCount: 800, hasComposer: false, hasInput: false,
    })).toBe("ok");
    // Short assistant reply containing the phrase inside a real UI.
    expect(classifyPage({
      text: "出错了", elementCount: 300, hasComposer: false, hasInput: false,
    })).toBe("ok");
  });

  it("login and loading pages are not errors", () => {
    expect(classifyPage({
      text: "登录 Muse 邮箱 验证码", elementCount: 40, hasComposer: false, hasInput: true,
    })).toBe("ok");
    expect(classifyPage({
      text: "", elementCount: 3, hasComposer: false, hasInput: false,
    })).toBe("unknown");
    expect(classifyPage({
      text: "加载中", elementCount: 8, hasComposer: false, hasInput: false,
    })).toBe("unknown");
  });

  it("backoff schedule matches the Rust host", () => {
    expect([...RETRY_BACKOFF_SECS]).toEqual([3, 8, 20]);
    expect(MAX_RETRIES).toBe(3);
  });
});
