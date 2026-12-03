import { useRef, type KeyboardEvent, type PointerEvent } from 'react';

export function SidebarResizeHandle({ side, width, min, max, defaultWidth, onWidth, onResize }: {
  side: 'left' | 'right'; width: number; min: number; max: number; defaultWidth: number;
  onWidth: (width: number) => void; onResize: (resizing: boolean) => void;
}) {
  const drag = useRef<{ pointerId: number; start: number; width: number } | null>(null);
  const direction = side === 'left' ? 1 : -1;
  const update = (next: number) => onWidth(Math.min(max, Math.max(min, next)));

  function start(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0 || drag.current) return;
    drag.current = { pointerId: event.pointerId, start: event.clientX, width };
    event.currentTarget.setPointerCapture(event.pointerId);
    onResize(true);
  }

  function move(event: PointerEvent<HTMLDivElement>) {
    const current = drag.current;
    if (current?.pointerId === event.pointerId) update(current.width + (event.clientX - current.start) * direction);
  }

  function end(event: PointerEvent<HTMLDivElement>) {
    if (drag.current?.pointerId !== event.pointerId) return;
    drag.current = null;
    onResize(false);
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    const step = (event.shiftKey ? 20 : 10) * direction;
    switch (event.key) {
      case 'ArrowLeft': update(width - step); break;
      case 'ArrowRight': update(width + step); break;
      case 'Home': update(min); break;
      case 'End': update(max); break;
      default: return;
    }
    event.preventDefault();
  }

  return <div className={`sidebar-resize-handle sidebar-resize-handle--${side}`} role="separator"
    aria-label={`Resize ${side} sidebar`} aria-orientation="vertical" aria-valuemin={min} aria-valuemax={max}
    aria-valuenow={width} aria-valuetext={`${width} pixels`} tabIndex={0}
    onPointerDown={start} onPointerMove={move} onPointerUp={end} onPointerCancel={end}
    onLostPointerCapture={end} onDoubleClick={() => update(defaultWidth)} onKeyDown={keyDown}/>;
}
