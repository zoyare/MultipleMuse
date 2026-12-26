import { describe, expect, it } from "vitest";
import { anyOverlayOpen, embeddedPaneVisible, type OverlayFlags } from "./overlay";

const none: OverlayFlags = {
  addAccount: false, editAccount: false, deleteAccount: false,
  manualQuota: false, skillFill: false, commandPalette: false,
};
const only = (k: keyof OverlayFlags): OverlayFlags => ({ ...none, [k]: true });

describe("stage12 overlay hides embedded pane", () => {
  it("visible on account page with no overlay", () => {
    expect(embeddedPaneVisible("account", none)).toBe(true);
  });
  it("every overlay hides the pane (add/rename/delete/quota/skill/palette)", () => {
    for (const k of Object.keys(none) as (keyof OverlayFlags)[]) {
      expect(anyOverlayOpen(only(k))).toBe(true);
      expect(embeddedPaneVisible("account", only(k))).toBe(false);
    }
  });
  it("nested overlays: closing one of two keeps it hidden, closing both restores", () => {
    const both = { ...only("addAccount"), commandPalette: true };
    expect(embeddedPaneVisible("account", both)).toBe(false);
    expect(embeddedPaneVisible("account", only("commandPalette"))).toBe(false);
    expect(embeddedPaneVisible("account", none)).toBe(true);
  });
  it("non-account pages never show the pane, overlay or not", () => {
    for (const page of ["dashboard", "accounts", "settings", "group"]) {
      expect(embeddedPaneVisible(page, none)).toBe(false);
      expect(embeddedPaneVisible(page, only("addAccount"))).toBe(false);
    }
  });
  it("switching to account page while overlay open stays hidden until close", () => {
    // Global shortcut switches account mid-dialog: pane stays hidden,
    // then closing the dialog restores the (new) current account page.
    expect(embeddedPaneVisible("account", only("deleteAccount"))).toBe(false);
    expect(embeddedPaneVisible("account", none)).toBe(true);
  });
});
