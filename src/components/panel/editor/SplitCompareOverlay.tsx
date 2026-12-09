import { useCallback, useRef } from 'react';
import { MoveHorizontal } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { RenderSize } from '../../../hooks/useImageRenderSize';

const MIN_POSITION = 2;
const MAX_POSITION = 98;

const clampPosition = (position: number) => Math.min(MAX_POSITION, Math.max(MIN_POSITION, position));

interface SplitCompareOverlayProps {
  visible: boolean;
  originalUrl: string | null;
  position: number;
  imageRenderSize: RenderSize;
  onPositionChange(nextPosition: number): void;
}

export default function SplitCompareOverlay({
  visible,
  originalUrl,
  position,
  imageRenderSize,
  onPositionChange,
}: SplitCompareOverlayProps) {
  const { t } = useTranslation();
  const frameRef = useRef<HTMLDivElement>(null);
  const draggingRef = useRef(false);

  const updateFromClientX = useCallback(
    (clientX: number) => {
      const rect = frameRef.current?.getBoundingClientRect();
      if (!rect || rect.width <= 0) return;
      const pct = ((clientX - rect.left) / rect.width) * 100;
      onPositionChange(clampPosition(Math.round(pct * 10) / 10));
    },
    [onPositionChange],
  );

  if (!visible || !originalUrl || imageRenderSize.width <= 0 || imageRenderSize.height <= 0) {
    return null;
  }

  const clamped = clampPosition(position);

  const stopDragging = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!draggingRef.current) return;
    event.stopPropagation();
    draggingRef.current = false;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };

  return (
    <div
      ref={frameRef}
      className="pointer-events-none absolute z-30 select-none"
      style={{
        width: `${imageRenderSize.width}px`,
        height: `${imageRenderSize.height}px`,
      }}
    >
      <img
        alt={t('editor.compare.before')}
        className="pointer-events-none h-full w-full object-contain"
        draggable={false}
        src={originalUrl}
        style={{
          clipPath: `inset(0 ${100 - clamped}% 0 0)`,
        }}
      />

      <span className="pointer-events-none absolute left-3 top-3 rounded bg-black/65 px-2 py-0.5 text-[11px] font-medium text-white backdrop-blur-xs">
        {t('editor.compare.before')}
      </span>
      <span className="pointer-events-none absolute right-3 top-3 rounded bg-black/65 px-2 py-0.5 text-[11px] font-medium text-white backdrop-blur-xs">
        {t('editor.compare.after')}
      </span>

      <div
        aria-label={t('editor.toolbar.tooltips.splitCompare')}
        aria-valuemax={MAX_POSITION}
        aria-valuemin={MIN_POSITION}
        aria-valuenow={Math.round(clamped)}
        className="pointer-events-auto absolute inset-y-0 -ml-3 flex w-6 cursor-ew-resize items-center justify-center focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent"
        onDoubleClick={(event) => {
          event.stopPropagation();
          onPositionChange(50);
        }}
        onKeyDown={(event) => {
          const step = event.shiftKey ? 10 : 2;
          const keys: Record<string, number> = {
            ArrowLeft: clamped - step,
            ArrowDown: clamped - step,
            ArrowRight: clamped + step,
            ArrowUp: clamped + step,
            Home: MIN_POSITION,
            End: MAX_POSITION,
          };
          if (!Object.hasOwn(keys, event.key)) return;
          event.preventDefault();
          event.stopPropagation();
          onPositionChange(clampPosition(keys[event.key]));
        }}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          event.stopPropagation();
          event.preventDefault();
          event.currentTarget.focus({ preventScroll: true });
          draggingRef.current = true;
          event.currentTarget.setPointerCapture(event.pointerId);
          updateFromClientX(event.clientX);
        }}
        onPointerMove={(event) => {
          if (!draggingRef.current) return;
          event.stopPropagation();
          updateFromClientX(event.clientX);
        }}
        onPointerUp={stopDragging}
        onPointerCancel={stopDragging}
        onLostPointerCapture={() => {
          draggingRef.current = false;
        }}
        role="slider"
        style={{ left: `${clamped}%` }}
        tabIndex={0}
      >
        <div className="h-full w-[1.5px] bg-white/90 shadow-[0_0_4px_rgba(0,0,0,0.8)]" />
        <div className="absolute flex h-7 w-7 items-center justify-center rounded-full border border-white/80 bg-black/75 text-white shadow-md">
          <MoveHorizontal aria-hidden="true" size={14} strokeWidth={2} />
        </div>
      </div>
    </div>
  );
}
