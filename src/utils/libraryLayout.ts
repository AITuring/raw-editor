const MIN_LIBRARY_WIDTH = 420;
const COLLAPSED_FOLDERS = 48;
const MIN_FOLDERS = 200;
const MIN_CONTEXT = 280;
const SHELL_GAP = 8;

// Constrain the displayed widths only. Restoring the window restores the user's panel sizes.
export function getLibraryLayout(viewport: number, folders: number, context: number | null) {
  const gutters = SHELL_GAP * (2 + Number(folders > 0) + Number(context !== null));
  const budget = viewport - gutters - MIN_LIBRARY_WIDTH;
  const maxRight = Math.max(MIN_CONTEXT, Math.min(600, budget - (folders ? COLLAPSED_FOLDERS : 0)));
  // A collapsed Develop tool rail shares this preference, but the library has no right-hand rail.
  const right = context === null ? 0 : Math.min(maxRight, Math.max(MIN_CONTEXT, context < 200 ? 368 : context));
  const maxLeft = Math.min(600, budget - right);
  const compact = maxLeft < MIN_FOLDERS;
  const left = compact ? Math.min(folders, COLLAPSED_FOLDERS) : Math.min(maxLeft, folders);
  return { left, right, maxLeft, maxRight, compact, minRight: MIN_CONTEXT };
}
