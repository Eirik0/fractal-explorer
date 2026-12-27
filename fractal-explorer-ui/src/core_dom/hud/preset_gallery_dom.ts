import { FRACTAL_FAMILY_LABELS } from "../../core_protocol/explorer_commands.ts";
import {
  FRACTAL_JULIA,
  FRACTAL_MANDELBROT,
  type FractalDescriptor,
  type PresetDescriptor,
} from "../../core_protocol/protocol_api.ts";
import { toSafeUrl } from "../safe_url.ts";

export const PRESET_THUMBNAIL_WIDTH = 192;
export const PRESET_THUMBNAIL_HEIGHT = 128;

export interface PresetGalleryDomOptions {
  readonly presets: readonly PresetDescriptor[];
  readonly onSelectPreset: (preset: PresetDescriptor) => void;
  readonly onClose: () => void;
  readonly signal?: AbortSignal | undefined;
}

export interface PresetGalleryDom {
  readonly panel: HTMLElement;
  readonly saveScroll: () => void;
  readonly restoreScroll: () => void;
}

type PresetFamilyFilter = "all" | FractalDescriptor["fractal"];

interface PresetCardEntry {
  readonly preset: PresetDescriptor;
  readonly button: HTMLButtonElement;
}

interface PresetFilterButtonEntry {
  readonly filter: PresetFamilyFilter;
  readonly button: HTMLButtonElement;
}

const FILTER_OPTIONS: readonly (readonly [PresetFamilyFilter, string])[] = [
  ["all", "All"],
  [FRACTAL_MANDELBROT, FRACTAL_FAMILY_LABELS[FRACTAL_MANDELBROT]],
  [FRACTAL_JULIA, FRACTAL_FAMILY_LABELS[FRACTAL_JULIA]],
];

export function createPresetGalleryDom(options: PresetGalleryDomOptions): PresetGalleryDom {
  const listenerOptions = options.signal ? { signal: options.signal } : undefined;
  const panel = document.createElement("section");
  panel.id = "presets-panel";
  panel.classList.add("ui-panel", "floating-panel", "presets-panel", "hidden");
  panel.setAttribute("aria-labelledby", "presets-panel-title");

  let activeFilter: PresetFamilyFilter | undefined = undefined;
  let savedScrollTop = 0;
  let filterButtons: readonly PresetFilterButtonEntry[] = [];
  const { grid, cards } = createPresetGrid(
    options.presets,
    options.onSelectPreset,
    listenerOptions,
  );

  const applyFilter = (nextFilter: PresetFamilyFilter): void => {
    if (activeFilter === nextFilter) {
      return;
    }
    activeFilter = nextFilter;
    for (const entry of filterButtons) {
      const active = entry.filter === nextFilter;
      entry.button.classList.toggle("active", active);
      entry.button.setAttribute("aria-pressed", String(active));
    }
    for (const card of cards) {
      const visible = nextFilter === "all" || card.preset.fractal.fractal === nextFilter;
      card.button.classList.toggle("hidden", !visible);
    }
    grid.scrollTop = 0;
    savedScrollTop = 0;
  };

  const header = createPanelHeader(options.onClose, listenerOptions);
  const filterBar = createFilterBar(applyFilter, listenerOptions);
  filterButtons = filterBar.buttons;
  applyFilter("all");

  panel.append(header, filterBar.container, grid);
  return {
    panel,
    saveScroll: (): void => {
      savedScrollTop = grid.scrollTop;
    },
    restoreScroll: (): void => {
      grid.scrollTop = savedScrollTop;
    },
  };
}

function createPanelHeader(
  onClose: () => void,
  listenerOptions: AddEventListenerOptions | undefined,
): HTMLElement {
  const title = document.createElement("h2");
  title.id = "presets-panel-title";
  title.classList.add("panel-title");
  title.textContent = "Presets";

  const closeButton = document.createElement("button");
  closeButton.type = "button";
  closeButton.classList.add("ui-interactive", "panel-close");
  closeButton.ariaLabel = "Close presets";
  closeButton.textContent = "\u2715";
  closeButton.addEventListener("click", onClose, listenerOptions);

  const header = document.createElement("header");
  header.classList.add("panel-header");
  header.append(title, closeButton);
  return header;
}

function createFilterBar(
  onSelectFilter: (filter: PresetFamilyFilter) => void,
  listenerOptions: AddEventListenerOptions | undefined,
): {
  readonly container: HTMLDivElement;
  readonly buttons: readonly PresetFilterButtonEntry[];
} {
  const container = document.createElement("div");
  container.classList.add("preset-filters");
  container.setAttribute("role", "group");
  container.setAttribute("aria-label", "Filter presets by family");

  const buttons: PresetFilterButtonEntry[] = [];
  for (const [filter, label] of FILTER_OPTIONS) {
    const button = document.createElement("button");
    button.type = "button";
    button.classList.add("ui-interactive", "preset-filter-button");
    button.textContent = label;
    button.addEventListener(
      "click",
      () => {
        onSelectFilter(filter);
      },
      listenerOptions,
    );
    buttons.push({ filter, button });
    container.append(button);
  }
  return { container, buttons };
}

function createPresetGrid(
  presets: readonly PresetDescriptor[],
  onSelectPreset: (preset: PresetDescriptor) => void,
  listenerOptions: AddEventListenerOptions | undefined,
): {
  readonly grid: HTMLDivElement;
  readonly cards: readonly PresetCardEntry[];
} {
  const grid = document.createElement("div");
  grid.classList.add("preset-grid");

  const cards: PresetCardEntry[] = [];
  for (const preset of presets) {
    const button = createPresetCard(preset, onSelectPreset, listenerOptions);
    cards.push({ preset, button });
    grid.append(button);
  }
  return { grid, cards };
}

function createPresetCard(
  preset: PresetDescriptor,
  onSelectPreset: (preset: PresetDescriptor) => void,
  listenerOptions: AddEventListenerOptions | undefined,
): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.classList.add("ui-interactive", "preset-card");
  button.dataset["presetId"] = preset.id;

  const image = document.createElement("img");
  image.classList.add("preset-thumbnail");
  image.alt = "";
  image.setAttribute("aria-hidden", "true");
  image.draggable = false;
  image.decoding = "async";
  // Set loading="lazy" before src so Gecko and WebKit defer thumbnail fetches while panel is hidden.
  image.setAttribute("loading", "lazy");
  image.width = PRESET_THUMBNAIL_WIDTH;
  image.height = PRESET_THUMBNAIL_HEIGHT;
  image.setAttribute("src", toSafeUrl(resolvePresetThumbnailUrl(preset)));

  const name = document.createElement("span");
  name.classList.add("preset-name");
  name.textContent = preset.name;

  const subtitle = document.createElement("span");
  subtitle.classList.add("preset-subtitle");
  subtitle.textContent = preset.subtitle;

  const meta = document.createElement("span");
  meta.classList.add("preset-meta");
  meta.append(name, subtitle);

  button.append(image, meta);
  button.addEventListener(
    "click",
    () => {
      onSelectPreset(preset);
    },
    listenerOptions,
  );
  return button;
}

function resolvePresetThumbnailUrl(preset: PresetDescriptor): string {
  switch (preset.fractal.fractal) {
    case FRACTAL_JULIA: {
      return new URL(`./presets/julia/${preset.id}.png`, import.meta.url).href;
    }
    case FRACTAL_MANDELBROT: {
      return new URL(`./presets/mandelbrot/${preset.id}.png`, import.meta.url).href;
    }
  }
}
