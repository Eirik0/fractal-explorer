import { toSafeUrl } from "../../safe_url.ts";
import { type NormalizedMapPoint } from "./julia_map_math.ts";

let nextJuliaMapId = 0;

const MAP_INTRINSIC_SIZE = 240;
const MANDELBROT_MAP_URL = new URL("./mandelbrot_map.png", import.meta.url).href;

export interface JuliaMapDom {
  readonly element: HTMLDivElement;
  readonly mapFrame: HTMLDivElement;
  readonly setReticle: (point: NormalizedMapPoint) => void;
}

export function createJuliaMapDom(initialPoint: NormalizedMapPoint): JuliaMapDom {
  const labelId = allocateJuliaMapId();
  const label = createMapLabel("Mandelbrot c-map", labelId);
  const image = createMapImage();
  const reticle = createReticle();

  const mapFrame = document.createElement("div");
  mapFrame.classList.add("julia-map-frame");
  mapFrame.tabIndex = 0;
  mapFrame.setAttribute("role", "application");
  mapFrame.setAttribute("aria-labelledby", labelId);
  mapFrame.setAttribute("aria-roledescription", "2D coordinate picker");
  mapFrame.setAttribute(
    "aria-description",
    "Drag or use arrow keys to adjust Julia c; hold Shift for fine steps",
  );
  mapFrame.append(image, reticle);

  const element = document.createElement("div");
  element.classList.add("setting-control", "julia-map-control");
  element.append(label, mapFrame);

  const setReticle = (point: NormalizedMapPoint): void => {
    reticle.style.setProperty("--reticle-x", `${(point.x * 100).toFixed(4)}%`);
    reticle.style.setProperty("--reticle-y", `${(point.y * 100).toFixed(4)}%`);
    reticle.classList.toggle("out-of-bounds", !point.inBounds);
  };

  setReticle(initialPoint);

  return {
    element,
    mapFrame,
    setReticle,
  };
}

function createMapLabel(text: string, id: string): HTMLSpanElement {
  const label = document.createElement("span");
  label.classList.add("setting-label");
  label.id = id;
  label.textContent = text;
  return label;
}

function createMapImage(): HTMLImageElement {
  const image = document.createElement("img");
  image.classList.add("julia-map-image");
  image.setAttribute("src", toSafeUrl(MANDELBROT_MAP_URL));
  image.alt = "";
  image.setAttribute("aria-hidden", "true");
  image.draggable = false;
  image.decoding = "async";
  image.width = MAP_INTRINSIC_SIZE;
  image.height = MAP_INTRINSIC_SIZE;
  return image;
}

function createReticle(): HTMLDivElement {
  const reticle = document.createElement("div");
  reticle.classList.add("julia-map-reticle");
  reticle.setAttribute("aria-hidden", "true");
  reticle.append(
    createReticlePart("julia-map-reticle-horizontal"),
    createReticlePart("julia-map-reticle-vertical"),
    createReticlePart("julia-map-reticle-dot"),
  );
  return reticle;
}

function createReticlePart(className: string): HTMLDivElement {
  const part = document.createElement("div");
  part.classList.add(className);
  return part;
}

function allocateJuliaMapId(): string {
  nextJuliaMapId += 1;
  return `julia-map-label-${nextJuliaMapId.toString()}`;
}
