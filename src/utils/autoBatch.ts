// Loading a confirmed sidecar into the active editor is not an interactive edit.
// Do not propagate its per-photo values to other selected images through Auto Sync.
export const loadedBatchEdits = new WeakSet<object>();

export interface AutoReceipt {
  saved: string[];
  failed: [string, string][];
}
export interface BatchProgress {
  total: number;
  saved: number;
  failed: { path: string; error: string }[];
  remaining: string[];
}

export const unfinished = ({ failed, remaining }: BatchProgress) => [...failed.map(({ path }) => path), ...remaining];

// A result is progress only after native code confirms the write for that exact photo.
export async function processAutoBatch(
  paths: string[],
  applyOne: (path: string) => Promise<AutoReceipt>,
  shouldStop: () => boolean,
  onProgress: (state: BatchProgress) => void,
) {
  const unique = [...new Set(paths)];
  let state: BatchProgress = { total: unique.length, saved: 0, failed: [], remaining: unique };
  onProgress(state);
  for (const path of unique) {
    if (shouldStop()) break;
    const next = { ...state, remaining: state.remaining.slice(1) };
    try {
      const result = await applyOne(path);
      if (result.saved.length !== 1 || result.saved[0] !== path || result.failed.length) {
        throw new Error(result.failed.find(([file]) => file === path)?.[1] ?? 'Missing save confirmation');
      }
      next.saved++;
    } catch (error) {
      next.failed = [...state.failed, { path, error: String(error) }];
    }
    state = next;
    onProgress(state);
  }
  return state;
}
