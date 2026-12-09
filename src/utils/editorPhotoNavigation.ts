import type { ImageFile } from '../components/ui/AppProperties';

export function getAdjacentEditorPhoto(
  images: readonly Pick<ImageFile, 'path'>[],
  currentPath: string,
  selectedPaths: readonly string[],
  direction: -1 | 1,
): string | null {
  const selection = new Set(selectedPaths);
  const photos =
    selection.size > 1 && selection.has(currentPath) ? images.filter(({ path }) => selection.has(path)) : images;
  const currentIndex = photos.findIndex(({ path }) => path === currentPath);
  if (currentIndex < 0 || photos.length < 2) return null;

  const index = (currentIndex + direction + photos.length) % photos.length;
  return photos[index].path;
}
