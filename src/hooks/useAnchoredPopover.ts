import { useLayoutEffect, useRef, type RefObject } from 'react';

// Keep menus in their original DOM and focus scope, above clipping panels and modal footers.
export function useAnchoredPopover(
  open: boolean,
  anchor: RefObject<HTMLElement | null>,
  setOpen: (open: boolean) => void,
  matchWidth = true,
) {
  const menu = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const trigger = anchor.current;
    const popup = menu.current;
    if (!open || !trigger || !popup) return;

    popup.showPopover?.();
    const style = getComputedStyle(popup);
    const gap = parseFloat(style.getPropertyValue('--ui-space-2')) || 8;
    const inset = parseFloat(style.getPropertyValue('--ui-viewport-inset')) || 12;
    const position = () => {
      const rect = trigger.getBoundingClientRect();
      const below = window.innerHeight - rect.bottom - gap - inset;
      const above = rect.top - gap - inset;
      if (matchWidth) popup.style.width = rect.width + 'px';
      const width = popup.offsetWidth;
      const left = Math.max(inset, Math.min(rect.right - width, window.innerWidth - width - inset));
      const content = popup.firstElementChild;
      const height = Math.min(
        content?.scrollHeight ?? 0,
        parseFloat(content ? getComputedStyle(content).maxHeight : '') || Infinity,
      );
      const flip = below < height && above > below;

      popup.style.left = left + 'px';
      popup.style.top = flip ? 'auto' : rect.bottom + gap + 'px';
      popup.style.bottom = flip ? window.innerHeight - rect.top + gap + 'px' : 'auto';
      popup.style.maxHeight = Math.max(0, flip ? above : below) + 'px';
      popup.style.transformOrigin = flip ? 'bottom right' : 'top right';
    };
    position();
    const observer = new ResizeObserver(position);
    observer.observe(trigger);
    observer.observe(popup);
    const visibility = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) setOpen(false);
    });
    visibility.observe(trigger);
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && event.target.contains(trigger)) position();
    };
    window.addEventListener('resize', position);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      observer.disconnect();
      visibility.disconnect();
      window.removeEventListener('resize', position);
      window.removeEventListener('scroll', onScroll, true);
    };
  }, [open, anchor, setOpen, matchWidth]);

  return menu;
}
