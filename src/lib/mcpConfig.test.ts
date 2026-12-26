import { describe, expect, it } from "vitest";
import {
  buildMcpCallText, buildMcpSaveToAccountText, candidateMcpPaths,
  isSecretKey, maskSecret, parseMcpJson, redactedMcpJson,
  validateMcpDraft, SECRET_PLACEHOLDER,
} from "./mcpConfig";
import type { McpConfig } from "./types";

const config = (extra: Partial<McpConfig> = {}): McpConfig => ({
  id: "m1", name: "demo-mcp", transport: "stdio", command: "npx",
  args: ["-y", "server", "--token=abc123"], url: "",
  env: { API_KEY: "sk-secret", REGION: "cn" },
  headers: { Authorization: "Bearer xyz" },
  sourceUrl: "", sourcePath: "", boundAccountIds: [], saveMarks: [],
  createdAt: 1, updatedAt: 1, ...extra,
});

describe("parseMcpJson", () => {
  it("standard mcpServers format", () => {
    const parsed = parseMcpJson(JSON.stringify({
      mcpServers: {
        a: { command: "npx", args: ["-y", "s"], env: { API_KEY: "k" } },
        b: { type: "sse", url: "https://example.com/sse" },
      },
    }));
    if ("error" in parsed) throw new Error(parsed.error);
    expect(parsed.drafts.map((d) => d.name)).toEqual(["a", "b"]);
    expect(parsed.drafts[0].transport).toBe("stdio");
    expect(parsed.drafts[1].transport).toBe("sse");
  });
  it("single server object", () => {
    const parsed = parseMcpJson('{"name":"solo","url":"https://example.com/mcp"}');
    if ("error" in parsed) throw new Error(parsed.error);
    expect(parsed.drafts[0]).toMatchObject({ name: "solo", transport: "http" });
  });
  it("invalid JSON / missing fields are readable errors", () => {
    expect(parseMcpJson("{oops")).toMatchObject({ error: expect.stringContaining("JSON 解析失败") });
    expect(parseMcpJson('{"mcpServers":{"a":{}}}'))
      .toMatchObject({ error: expect.stringContaining("command") });
    expect(parseMcpJson('{"foo":1}')).toMatchObject({ error: expect.any(String) });
    expect(parseMcpJson('{"mcpServers":{"a":{"type":"http","url":"http://example.com"}}}'))
      .toMatchObject({ error: expect.stringContaining("https") });
    // localhost http is the documented exception
    const local = parseMcpJson('{"mcpServers":{"a":{"type":"http","url":"http://localhost:3000/mcp"}}}');
    expect("drafts" in local).toBe(true);
  });
});

describe("candidateMcpPaths", () => {
  it("common locations first", () => {
    expect(candidateMcpPaths([
      "README.md", ".cursor/mcp.json", "mcp.json",
      "claude_desktop_config.json", "src/index.ts",
    ])).toEqual(["mcp.json", ".cursor/mcp.json", "claude_desktop_config.json"]);
  });
});

describe("secret handling", () => {
  it("recognizes and masks secret keys", () => {
    expect(isSecretKey("API_KEY")).toBe(true);
    expect(isSecretKey("Authorization")).toBe(true);
    expect(isSecretKey("REGION")).toBe(false);
    expect(maskSecret("sk-secret-value")).not.toContain("secret");
  });
  it("redacted JSON / save message / call text never contain secrets", () => {
    for (const text of [
      redactedMcpJson(config()),
      buildMcpSaveToAccountText(config()),
      buildMcpCallText(config(), "full"),
      buildMcpCallText(config(), "short"),
    ]) {
      for (const secret of ["sk-secret", "Bearer xyz", "abc123"]) {
        expect(text).not.toContain(secret);
      }
    }
    expect(redactedMcpJson(config())).toContain(SECRET_PLACEHOLDER);
    expect(redactedMcpJson(config())).toContain("cn");
    expect(buildMcpSaveToAccountText(config())).toContain("安全入口");
    expect(buildMcpCallText(config(), "short")).toContain("「demo-mcp」");
  });
  it("validation", () => {
    expect(validateMcpDraft({
      name: "", transport: "stdio", command: "npx", args: [], url: "", env: {}, headers: {},
    })).toContain("名称");
    expect(validateMcpDraft({
      name: "x", transport: "http", command: "", args: [], url: "", env: {}, headers: {},
    })).toContain("url");
  });
});
