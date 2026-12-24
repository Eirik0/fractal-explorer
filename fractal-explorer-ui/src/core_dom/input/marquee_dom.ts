import { type MarqueeRect } from "./gesture_math.ts";

export interface MarqueeOverlay {
  readonly show: (selection: MarqueeRect, frame: MarqueeRect) => void;
  readonly hide: () => void;
  readonly dispose: () => void;
}

export function createMarqueeOverlay(stage: HTMLElement): MarqueeOverlay {
  const overlay = document.createElement("div");
  overlay.classList.add("marquee-overlay", "hidden");
  overlay.setAttribute("aria-hidden", "true");

  const frame = document.createElement("div");
  frame.classList.add("marquee-frame");

  const selection = document.createElement("div");
  selection.classList.add("marquee-selection");

  overlay.append(frame, selection);
  stage.append(overlay);

  return {
    show: (selectionRect: MarqueeRect, frameRect: MarqueeRect): void => {
      setRectProperties(overlay, "--marquee-selection", selectionRect);
      setRectProperties(overlay, "--marquee-frame", frameRect);
      overlay.classList.remove("hidden");
    },
    hide: (): void => {
      overlay.classList.add("hidden");
    },
    dispose: (): void => {
      overlay.remove();
    },
  };
}

function setRectProperties(element: HTMLElement, prefix: string, rect: MarqueeRect): void {
  element.style.setProperty(`${prefix}-left`, `${rect.left.toString()}px`);
  element.style.setProperty(`${prefix}-top`, `${rect.top.toString()}px`);
  element.style.setProperty(`${prefix}-width`, `${rect.width.toString()}px`);
  element.style.setProperty(`${prefix}-height`, `${rect.height.toString()}px`);
}
