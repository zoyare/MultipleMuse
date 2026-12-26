import { describe, expect, it, vi } from "vitest";
import {
  buildSaveToAccountText, buildSkillFillText, candidateSkillPaths,
  fetchSkill, findDuplicate, listSkillCandidates, parseGithubInput,
  parseSkillMarkdown, GithubSkillError, MAX_SKILL_BYTES,
} from "./githubSkill";
import type { ImportedSkill } from "./types";

const skill = (extra: Partial<ImportedSkill> = {}): ImportedSkill => ({
  id: "s1", name: "demo", description: "desc", content: "# Demo\nbody",
  sourceUrl: "https://github.com/o/r", sourcePath: "SKILL.md",
  importedAt: 1, boundAccountIds: [], saveMarks: [], ...extra,
});

describe("parseGithubInput", () => {
  it("repo URL, shorthand, tree, blob, raw, api", () => {
    expect(parseGithubInput("https://github.com/owner/repo")).toEqual({
      target: { kind: "repo", owner: "owner", repo: "repo", branch: null, path: null },
    });
    expect(parseGithubInput("owner/repo")).toEqual({
      target: { kind: "repo", owner: "owner", repo: "repo", branch: null, path: null },
    });
    expect(parseGithubInput("https://github.com/o/r/tree/main")).toEqual({
      target: { kind: "repo", owner: "o", repo: "r", branch: "main", path: null },
    });
    expect(parseGithubInput("https://github.com/o/r/blob/main/skills/x/SKILL.md")).toEqual({
      target: { kind: "file", owner: "o", repo: "r", branch: "main", path: "skills/x/SKILL.md" },
    });
    expect(parseGithubInput("https://raw.githubusercontent.com/o/r/main/SKILL.md")).toEqual({
      target: { kind: "file", owner: "o", repo: "r", branch: "main", path: "SKILL.md" },
    });
    expect(parseGithubInput("https://api.github.com/repos/o/r/contents/SKILL.md?ref=dev")).toEqual({
      target: { kind: "file", owner: "o", repo: "r", branch: "dev", path: "SKILL.md" },
    });
  });
  it("rejects non-GitHub, http, credentials, garbage", () => {
    expect(parseGithubInput("https://example.com/o/r")).toEqual({ error: "not-github" });
    expect(parseGithubInput("http://github.com/o/r")).toEqual({ error: "invalid" });
    expect(parseGithubInput("https://user:pass@github.com/o/r")).toEqual({ error: "invalid" });
    expect(parseGithubInput("not a url")).toEqual({ error: "invalid" });
    expect(parseGithubInput("")).toEqual({ error: "empty" });
  });
});

describe("candidateSkillPaths", () => {
  it("root first, then .muse/skills, skills, others; non-SKILL.md ignored", () => {
    expect(candidateSkillPaths([
      "README.md", "skills/b/SKILL.md", "SKILL.md",
      ".muse/skills/a/SKILL.md", "docs/x/SKILL.md", "src/main.ts",
    ])).toEqual([
      "SKILL.md", ".muse/skills/a/SKILL.md", "skills/b/SKILL.md", "docs/x/SKILL.md",
    ]);
    expect(candidateSkillPaths(["README.md"])).toEqual([]);
  });
});

describe("parseSkillMarkdown", () => {
  it("frontmatter name/description, body kept", () => {
    const parsed = parseSkillMarkdown(
      "---\nname: my-skill\ndescription: \"Does things\"\n---\n# Title\nbody", "fallback");
    expect(parsed.name).toBe("my-skill");
    expect(parsed.description).toBe("Does things");
    expect(parsed.content).toContain("# Title");
  });
  it("falls back to heading, then directory name", () => {
    expect(parseSkillMarkdown("# Heading\nx", "dir").name).toBe("Heading");
    expect(parseSkillMarkdown("plain text", "dir").name).toBe("dir");
  });
});

describe("fetch with mock fetcher (no real GitHub)", () => {
  const jsonRes = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status });
  it("lists candidates from git trees", async () => {
    const fetcher = vi.fn(async (_url: string) => jsonRes({
      tree: [
        { path: "README.md", type: "blob" },
        { path: "skills/x/SKILL.md", type: "blob" },
      ],
    }));
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    await expect(listSkillCandidates(target, fetcher)).resolves.toEqual(["skills/x/SKILL.md"]);
    expect(String(fetcher.mock.calls[0][0])).toContain("api.github.com/repos/o/r/git/trees/");
  });
  it("rate limit and not-found are explicit errors", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: null, path: null };
    await expect(listSkillCandidates(target, async () => jsonRes({}, 403)))
      .rejects.toMatchObject({ code: "rate-limit" });
    await expect(listSkillCandidates(target, async () => jsonRes({}, 404)))
      .rejects.toMatchObject({ code: "not-found" });
    await expect(listSkillCandidates(target, async () => jsonRes({ tree: [] })))
      .rejects.toMatchObject({ code: "no-skill" });
  });
  it("fetches content, enforces size limit", async () => {
    const target = { kind: "repo" as const, owner: "o", repo: "r", branch: "main", path: null };
    const ok = await fetchSkill(target, "SKILL.md",
      async () => new Response("---\nname: n\n---\nbody"));
    expect(ok.name).toBe("n");
    expect(ok.sourceUrl).toBe("https://github.com/o/r");
    await expect(fetchSkill(target, "SKILL.md",
      async () => new Response("x".repeat(MAX_SKILL_BYTES + 1))))
      .rejects.toBeInstanceOf(GithubSkillError);
  });
});

describe("fill / save text assembly", () => {
  it("full fill is structured and leaves the request to the user", () => {
    const text = buildSkillFillText(skill(), "full");
    expect(text).toContain("请按以下 Skill 工作：demo");
    expect(text).toContain("# Demo");
    expect(text.trimEnd().endsWith("我的需求：")).toBe(true);
  });
  it("short call references the saved skill by name only", () => {
    const text = buildSkillFillText(skill(), "short");
    expect(text).toContain("「demo」");
    expect(text).not.toContain("# Demo");
  });
  it("save-to-account asks that Muse to save and confirm", () => {
    const text = buildSaveToAccountText(skill());
    expect(text).toContain("保存到你自己的记忆/自定义 Skill");
    expect(text).toContain("保存好后请回复确认");
    expect(text).toContain("# Demo");
  });
  it("duplicate detection by source url + path", () => {
    expect(findDuplicate([skill()], "https://github.com/o/r", "SKILL.md")?.id).toBe("s1");
    expect(findDuplicate([skill()], "https://github.com/o/r", "other/SKILL.md")).toBeUndefined();
  });
});
