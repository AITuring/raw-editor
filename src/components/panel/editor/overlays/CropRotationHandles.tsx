import { useEffect, useRef, type PointerEvent } from 'react';
import { useEditorStore } from '../../../../store/useEditorStore';
import type { Adjustments, Coord } from '../../../../utils/adjustments';
import { getCropDragRotation, getPointerAngle } from '../../../../utils/cropAngles';

const CORNERS = ['nw', 'ne', 'se', 'sw'];

interface RotationDrag {
  pointerId: number;
  imagePath: string;
  center: Coord;
  startAngle: number;
  rotation: number;
}

const getPointer = (event: PointerEvent): Coord => ({ x: event.clientX, y: event.clientY });

export default function CropRotationHandles({
  label,
  onRotate,
}: {
  label: string;
  onRotate: (updater: (previous: Adjustments) => Adjustments) => void;
}) {
  const dragRef = useRef<RotationDrag | null>(null);

  useEffect(
    () => () => {
      const editor = useEditorStore.getState();
      if (dragRef.current && editor.selectedImage?.path === dragRef.current.imagePath) {
        editor.setEditor({ isRotationActive: false, liveRotation: null });
      }
    },
    [],
  );

  const startRotation = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || !event.isPrimary || event.pointerType === 'touch') return;

    const editor = useEditorStore.getState();
    const canvas = event.currentTarget.closest('.crop-preview-canvas');
    if (!canvas || !editor.cropEditBase || !editor.selectedImage || editor.isRotationActive) return;

    const { left, top, width, height } = canvas.getBoundingClientRect();
    const center = { x: left + width / 2, y: top + height / 2 };
    const rotation = editor.adjustments.rotation || 0;
    dragRef.current = {
      center,
      rotation,
      imagePath: editor.selectedImage.path,
      pointerId: event.pointerId,
      startAngle: getPointerAngle(center, getPointer(event)),
    };
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    editor.setEditor({ isRotationActive: true, liveRotation: rotation });
  };

  const updateRotation = (event: PointerEvent<HTMLDivElement>, finish = false) => {
    const drag = dragRef.current;
    if (drag?.pointerId !== event.pointerId) return;
    const editor = useEditorStore.getState();
    if (finish) dragRef.current = null;
    if (!editor.isRotationActive || editor.selectedImage?.path !== drag.imagePath) return;

    event.stopPropagation();
    const rotation = getCropDragRotation(
      drag.rotation,
      drag.startAngle,
      getPointerAngle(drag.center, getPointer(event)),
    );
    if (finish) {
      onRotate((previous) => (rotation === drag.rotation ? previous : { ...previous, rotation }));
      editor.setEditor({ isRotationActive: false, liveRotation: null });
    } else if (rotation !== editor.liveRotation) {
      editor.setEditor({ liveRotation: rotation });
    }
  };

  const cancelRotation = (event: PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (drag?.pointerId !== event.pointerId) return;
    dragRef.current = null;
    const editor = useEditorStore.getState();
    if (editor.selectedImage?.path === drag.imagePath) {
      editor.setEditor({ isRotationActive: false, liveRotation: null });
    }
  };

  return CORNERS.map((corner) => (
    <div
      aria-hidden="true"
      className={`crop-rotate-area crop-rotate-area--${corner}`}
      key={corner}
      onDoubleClick={(event) => event.stopPropagation()}
      onLostPointerCapture={cancelRotation}
      onPointerCancel={cancelRotation}
      onPointerDown={startRotation}
      onPointerMove={updateRotation}
      onPointerUp={(event) => updateRotation(event, true)}
      title={label}
    />
  ));
}
