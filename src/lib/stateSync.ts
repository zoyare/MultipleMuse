/** v0.12 state synchronization guards.
 *
 * Two races are closed here, as pure logic so they are unit-testable:
 * 1. Stale responses: every AppState carries a monotonic `revision`;
 *    a response/event older than the newest applied state is dropped
 *    instead of overwriting fresher data.
 * 2. Whole-settings overwrites: settings commits are serialized
 *    through a patch queue. Each commit reads the *latest* persisted
 *    settings at execution time and merges only its own patch, so an
 *    opacity flush and a threshold flush in the same tick both land
 *    instead of the second clobbering the first with a stale snapshot.
 */
import type { AppState } from "./types";

/** Accept `next` unless it is provably older than `current`.
 * Missing revisions (older payloads) are always accepted. */
export function shouldAcceptState(
  currentRevision: number | undefined,
  nextRevision: number | undefined,
): boolean {
  if (currentRevision == null || nextRevision == null) return true;
  return nextRevision >= currentRevision;
}

export interface StateGate {
  /** True (and records the revision) when the state may be applied. */
  accept(state: Pick<AppState, "revision">): boolean;
  revision(): number | undefined;
}

export function createStateGate(): StateGate {
  let current: number | undefined;
  return {
    accept(state) {
      if (!shouldAcceptState(current, state.revision)) return false;
      if (state.revision != null) current = state.revision;
      return true;
    },
    revision: () => current,
  };
}

export type SettingsPatch<S> = Partial<S> | ((current: S) => Partial<S>);

/**
 * Serial patch queue for whole-object settings persistence.
 * `getCurrent` must return the latest known persisted settings;
 * `persist` receives the merged object and resolves true on success
 * (it is responsible for recording the new persisted state so the
 * next queued commit merges on top of it).
 */
export function createSettingsCommitter<S extends object>(
  getCurrent: () => S | null,
  persist: (merged: S) => Promise<boolean>,
): (patch: SettingsPatch<S>) => Promise<boolean> {
  let chain: Promise<unknown> = Promise.resolve();
  return (patch) => {
    const task = chain.then(async () => {
      const current = getCurrent();
      if (!current) return false;
      const partial = typeof patch === "function"
        ? (patch as (c: S) => Partial<S>)(current)
        : patch;
      return persist({ ...current, ...partial });
    });
    // A failed commit must not poison the queue for later commits.
    chain = task.catch(() => false);
    return task.catch(() => false);
  };
}
