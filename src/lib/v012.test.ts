import { describe, expect, it, vi } from "vitest";
import {
  buildMcpCallText, buildMcpSaveToAccountText, maskSecret, redactArgs,
  redactUrl, redactedMcpJson, SECRET_PLACEHOLDER,
} from "./mcpConfig";
import { redactBackupJson } from "./backup";
import {
  fetchSkill, listSkillCandidates, parseGithubInput, rateLimitRecovery,
  repoFileUrl, GithubSkillError,
} from "./githubSkill";
import { createShortcutDeduper, eventMatchesShortcut, normalizeKeyName } from "./stage8";
import { createSettingsCommitter, createStateGate, shouldAcceptState } from "./stateSync";
import { readableTextColor } from "./contrast";
import { clampPercent } from "./quota";
import type { McpConfig } from "./types";

const SECRETS = Array.from({ length: 20 }, (_, i) => `SECRET${i + 1}x`);

const nastyStdio = (): McpConfig => ({
  id: "m1", name: "nasty", transport: "stdio",
  command: `API_KEY=${SECRETS[5]} npx -y server --token=${SECRETS[6]} -H 'Authorization: Bearer ${SECRETS[7]}' --header=X-Api-Key:${SECRETS[8]}`,
  args: [
    "-y", "server", "--api-key", SECRETS[9],
    "-H", `Authorization: Bearer ${SECRETS[10]}`,
    `--header=Authorization: Bearer ${SECRETS[11]}`,
    `API_TOKEN=${SECRETS[12]}`,
    `--url=https://user:pass@h.example/x?token=${SECRETS[13]}`,
    "Authorization:", "Bearer", SECRETS[14],
    "--env", `FOO=${SECRETS[15]}`, "-e", "REGION=cn",
    `sk-${SECRETS[16]}secret`,
  ],
  url: "",
  env: { API_KEY: SECRETS[0], CUSTOM_THING: SECRETS[2], REGION: "cn", REF: "${MY_KEY}" },
  headers: {
    Authorization: `Bearer ${SECRETS[3]}`,
    "X-Custom": SECRETS[4],
    "Content-Type": "application/json",
  },
  sourceUrl: "", sourcePath: "", boundAccountIds: [], saveMarks: [],
  createdAt: 1, updatedAt: 1,
});

const nastyHttp = (): McpConfig => ({
  ...nastyStdio(), transport: "http", command: "", args: [],
  url: `https://user:pass@api.example.com/mcp?api_key=${SECRETS[0]}&region=cn#token=${SECRETS[1]}`,
});

describe("v0.12 MCP redaction (audit vectors)", () => {
  it("maskSecret reveals neither head/tail nor length", () => {
    expect(maskSecret("abcdef-secret")).toBe("••••••••");
    expect(maskSecret("ab")).toBe("••••••••");
    expect(maskSecret("")).toBe("");
  });

  it("all four exit paths are secret-free: chat / copy / preview / backup", async () => {
    for (const config of [nastyStdio(), nastyHttp()]) {
      const backupJson = JSON.stringify({
        app: "MultipleMuse", kind: "account-backup", version: 1,
        accounts: [{ name: "a", proxyUrl: "socks5://u:pass@h:1" }],
        mcpConfigs: [config],
      });
      const paths: Record<string, string> = {
        chatSave: buildMcpSaveToAccountText(config),
        chatCall: buildMcpCallText(config, "full"),
        copy: redactedMcpJson(config),
        preview: redactedMcpJson(config),
        backup: await redactBackupJson(backupJson),
      };
      for (const [path, text] of Object.entries(paths)) {
        for (const secret of SECRETS) {
          expect(text, `${path} leaked ${secret}`).not.toContain(secret);
        }
        expect(text, path).not.toContain("user:pass");
        expect(text, path).toContain(SECRET_PLACEHOLDER);
      }
      expect(paths.backup).not.toContain("proxyUrl");
    }
  });

  it("whitelisted non-sensitive env/header values survive; refs survive", () => {
    const text = redactedMcpJson(nastyStdio());
    expect(text).toContain('"REGION": "cn"');
    expect(text).toContain("${MY_KEY}");
    expect(text).toContain("application/json");
    expect(text).toContain("REGION=cn");
  });

  it("URL userinfo and sensitive query are stripped, benign query kept", () => {
    const out = redactUrl(nastyHttp().url);
    expect(out).not.toContain("user");
    expect(out).not.toContain(SECRETS[0]);
    expect(out).toContain("region=cn");
    expect(out).not.toContain("#");
  });

  it("args token forms: --flag value, -H, --header=, env assignment", () => {
    const out = redactArgs([
      "--token", "aaa", "-H", "X-Api-Key: bbb",
      "--header=Authorization: Bearer ccc", "MY_SECRET=ddd",
      "--region", "cn", "plain",
    ]).join(" ");
    for (const secret of ["aaa", "bbb", "ccc", "ddd"]) expect(out).not.toContain(secret);
    expect(out).toContain("--region cn");
    expect(out).toContain("plain");
  });
});

describe("v0.12 shortcut dedupe + key names", () => {
  it("same action within 300ms fires once; later/different fires", () => {
    const d = createShortcutDeduper(300);
    expect(d.shouldFire("palette", 1000)).toBe(true);
    expect(d.shouldFire("palette", 1100)).toBe(false); // global + local
    expect(d.shouldFire("previous", 1100)).toBe(true);
    expect(d.shouldFire("palette", 1300)).toBe(true);
  });

  it("space/esc/arrow key names map to spec vocabulary", () => {
    expect(normalizeKeyName(" ")).toBe("space");
    expect(normalizeKeyName("Escape")).toBe("esc");
    expect(normalizeKeyName("ArrowLeft")).toBe("left");
    const base = { ctrlKey: true, altKey: false, shiftKey: false, metaKey: false };
    expect(eventMatchesShortcut({ ...base, key: " " }, "ctrl+space")).toBe(true);
    expect(eventMatchesShortcut({ ...base, key: "Escape" }, "ctrl+esc")).toBe(true);
    expect(eventMatchesShortcut({ ...base, key: "ArrowDown" }, "ctrl+down")).toBe(true);
  });
});

describe("v0.12 revision gate + settings serialization", () => {
  it("stale revisions are dropped, missing revisions accepted", () => {
    expect(shouldAcceptState(5, 4)).toBe(false);
    expect(shouldAcceptState(5, 5)).toBe(true);
    expect(shouldAcceptState(5, 6)).toBe(true);
    expect(shouldAcceptState(undefined, 1)).toBe(true);
    expect(shouldAcceptState(5, undefined)).toBe(true);
    const gate = createStateGate();
    expect(gate.accept({ revision: 3 })).toBe(true);
    expect(gate.accept({ revision: 2 })).toBe(false);
    expect(gate.accept({ revision: 4 })).toBe(true);
    expect(gate.revision()).toBe(4);
  });

  it("opacity + threshold flushed in the same tick both persist", async () => {
    let current = { floatingOpacity: 1, lowQuotaThreshold: 20, theme: "light" };
    const persisted: typeof current[] = [];
    const commit = createSettingsCommitter(
      () => current,
      async (merged) => {
        // Slow first write: without serialization the second commit
        // would merge onto the pre-opacity snapshot and clobber it.
        await new Promise((r) => setTimeout(r, 10));
        current = merged;
        persisted.push({ ...merged });
        return true;
      },
    );
    const [a, b] = await Promise.all([
      commit({ floatingOpacity: 0.6 }),
      commit({ lowQuotaThreshold: 35 }),
    ]);
    expect(a).toBe(true);
    expect(b).toBe(true);
    expect(current.floatingOpacity).toBe(0.6);
    expect(current.lowQuotaThreshold).toBe(35);
    expect(persisted).toHaveLength(2);
  });

  it("a failed commit does not poison the queue", async () => {
    let current = { a: 1, b: 2 };
    let failFirst = true;
    const commit = createSettingsCommitter(
      () => current,
      async (merged) => {
        if (failFirst) { failFirst = false; return false; }
        current = merged;
        return true;
      },
    );
    expect(await commit({ a: 9 })).toBe(false);
    expect(await commit({ b: 7 })).toBe(true);
    expect(current).toEqual({ a: 1, b: 7 });
  });
});

describe("v0.12 GitHub import hardening", () => {
  it("malformed percent-escapes are a parse error, not a throw", () => {
    expect(parseGithubInput("https://github.com/o/r/blob/main/%zz.md"))
      .toEqual({ error: "invalid" });
    expect(parseGithubInput("https://github.com/%/r")).toEqual({ error: "invalid" });
  });

  it("known-branch files go straight to the raw domain", async () => {
    const target = { kind: "file" as const, owner: "o", repo: "r", branch: "main", path: "SKILL.md" };
    expect(repoFileUrl(target, "SKILL.md"))
      .toBe("https://raw.githubusercontent.com/o/r/main/SKILL.md");
    const fetcher = vi.fn(async (_url: string) => new Response("# Hi\nbody"));
    await fetchSkill(target, "SKILL.md", fetcher);
    expect(String(fetcher.mock.calls[0][0])).toContain("raw.githubusercontent.com");
    // Unknown branch still needs the contents API.
    expect(repoFileUrl({ ...target, branch: null }, "SKILL.md")).toContain("api.github.com");
  });

  it("fetch times out and unlocks instead of hanging", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    const hanging = (_url: string, init?: RequestInit) => new Promise<Response>((_res, rej) => {
      init?.signal?.addEventListener("abort", () => {
        const e = new Error("aborted"); e.name = "AbortError"; rej(e);
      });
    });
    await expect(listSkillCandidates(target, hanging, { timeoutMs: 20 }))
      .rejects.toMatchObject({ code: "timeout" });
  });

  it("caller cancellation aborts the fetch", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    const controller = new AbortController();
    const hanging = (_url: string, init?: RequestInit) => new Promise<Response>((_res, rej) => {
      init?.signal?.addEventListener("abort", () => {
        const e = new Error("aborted"); e.name = "AbortError"; rej(e);
      });
    });
    const promise = listSkillCandidates(target, hanging, { signal: controller.signal });
    controller.abort();
    await expect(promise).rejects.toMatchObject({ code: "aborted" });
  });

  it("403 reads Retry-After / X-RateLimit-Reset into the message", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    const reset = Math.floor(Date.now() / 1000) + 1800;
    const fetcher = async () => new Response("{}", {
      status: 403,
      headers: { "x-ratelimit-reset": String(reset) },
    });
    const err = await listSkillCandidates(target, fetcher).catch((e) => e);
    expect(err).toBeInstanceOf(GithubSkillError);
    expect(err.code).toBe("rate-limit");
    expect(err.message).toContain(new Date(reset * 1000).toLocaleString());
    expect(rateLimitRecovery(new Headers({ "retry-after": "120" }), 0)?.getTime()).toBe(120_000);
  });

  it("truncated tree is reported via callback", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    const onTruncated = vi.fn();
    const fetcher = async () => new Response(JSON.stringify({
      truncated: true,
      tree: [{ path: "SKILL.md", type: "blob" }],
    }));
    await expect(listSkillCandidates(target, fetcher, { onTruncated }))
      .resolves.toEqual(["SKILL.md"]);
    expect(onTruncated).toHaveBeenCalledTimes(1);
  });
});

describe("v0.12 contrast + percent clamp", () => {
  it("avatar text color follows background luminance", () => {
    expect(readableTextColor("#f59e0b")).toBe("#171a26"); // amber: dark text
    expect(readableTextColor("#0ea5e9")).toBe("#171a26"); // sky: dark text
    expect(readableTextColor("#7c5cff")).toBe("#ffffff"); // violet: white
    expect(readableTextColor("#64748b")).toBe("#ffffff");
    expect(readableTextColor("not-a-color")).toBe("#ffffff");
  });

  it("clampPercent bounds bar widths", () => {
    expect(clampPercent(120)).toBe(100);
    expect(clampPercent(-5)).toBe(0);
    expect(clampPercent(NaN)).toBe(0);
    expect(clampPercent(null)).toBe(0);
    expect(clampPercent(42)).toBe(42);
  });
});
