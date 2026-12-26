/** Trailing-edge debouncer for high-frequency settings controls
 * (sliders / number inputs). Dragging a slider used to fire dozens
 * of concurrent updateSettings invokes that raced each other. */
export interface Debouncer<T> {
  schedule(value: T): void;
  flush(): void;
  cancel(): void;
  pending(): boolean;
}

export function createDebouncer<T>(
  commit: (value: T) => void,
  delayMs = 300,
): Debouncer<T> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let last: { value: T } | null = null;
  const fire = () => {
    timer = null;
    if (last) {
      const { value } = last;
      last = null;
      commit(value);
    }
  };
  return {
    schedule(value: T) {
      last = { value };
      if (timer) clearTimeout(timer);
      timer = setTimeout(fire, delayMs);
    },
    flush() {
      if (timer) clearTimeout(timer);
      fire();
    },
    cancel() {
      if (timer) clearTimeout(timer);
      timer = null;
      last = null;
    },
    pending: () => last !== null,
  };
}
