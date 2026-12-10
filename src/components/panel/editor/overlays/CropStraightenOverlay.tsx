import { useRef, useState, type PointerEvent } from 'react';
import type { Coord } from '../../../../utils/adjustments';
import { getStraightenCorrection } from '../../../../utils/cropAngles';

const getPointer = (event: PointerEvent): Coord => ({ x: event.clientX, y: event.clientY });

export default function CropStraightenOverlay({ onStraighten }: { onStraighten: (correction: number) => void }) {
  const drag = useRef<{ id: number; start: Coord } | null>(null);
  const [line, setLine] = useState<{ start: Coord; end: Coord } | null>(null);

  const updateLine = (event: PointerEvent<HTMLDivElement>, start: Coord) => {
    const { left, top, width, height } = event.currentTarget.getBoundingClientRect();
    if (!width || !height) return;
    const local = (point: Coord) => ({ x: ((point.x - left) / width) * 100, y: ((point.y - top) / height) * 100 });
    setLine({ start: local(start), end: local(getPointer(event)) });
  };

  const clearLine = () => {
    drag.current = null;
    setLine(null);
  };

  return (
    <div
      className="absolute inset-0 z-10 cursor-crosshair touch-none"
      onLostPointerCapture={clearLine}
      onPointerCancel={clearLine}
      onPointerDown={(event) => {
        if (event.button !== 0 || !event.isPrimary) return;
        const pointer = getPointer(event);
        drag.current = { id: event.pointerId, start: pointer };
        event.currentTarget.setPointerCapture(event.pointerId);
        event.stopPropagation();
        updateLine(event, pointer);
      }}
      onPointerMove={(event) => {
        if (drag.current?.id === event.pointerId) {
          event.stopPropagation();
          updateLine(event, drag.current.start);
        }
      }}
      onPointerUp={(event) => {
        if (drag.current?.id !== event.pointerId) return;
        event.stopPropagation();
        const correction = getStraightenCorrection(drag.current.start, getPointer(event));
        clearLine();
        if (correction !== null) onStraighten(correction);
      }}
    >
      {line && (
        <svg aria-hidden="true" className="pointer-events-none absolute inset-0 size-full">
          <line
            stroke="var(--app-accent)"
            strokeDasharray="4 4"
            strokeWidth="2"
            vectorEffect="non-scaling-stroke"
            x1={`${line.start.x}%`}
            x2={`${line.end.x}%`}
            y1={`${line.start.y}%`}
            y2={`${line.end.y}%`}
          />
        </svg>
      )}
    </div>
  );
}
