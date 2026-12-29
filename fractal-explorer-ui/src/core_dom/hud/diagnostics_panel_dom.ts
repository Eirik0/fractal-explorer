import { assert } from "../../core_protocol/assert.ts";
import { type ViewportTelemetry } from "../../core_protocol/transport_api.ts";
import {
  type FormattedRenderStatus,
  type PassProgressTier,
  formatViewReadout,
} from "./render_status_format.ts";

const EMPTY_VALUE_TEXT = "\u2014";
const IDLE_STATUS_TEXT = "Idle";

export interface DiagnosticsPanelDom {
  readonly panel: HTMLElement;
  readonly setRenderStatus: (status: FormattedRenderStatus) => void;
  readonly onBeforeClose: () => void;
  readonly onAfterOpen: () => void;
}

interface PassBadgeElements {
  readonly root: HTMLLIElement;
  readonly label: HTMLSpanElement;
  readonly percent: HTMLSpanElement;
  progressText: string;
  complete: boolean;
  active: boolean;
}

interface DiagnosticsPanelElements {
  readonly panel: HTMLElement;
  readonly body: HTMLDivElement;
  readonly centerValue: HTMLElement;
  readonly scaleValue: HTMLElement;
  readonly rotationValue: HTMLElement;
  readonly resolutionValue: HTMLElement;
  readonly renderStatusValue: HTMLElement;
  readonly passesList: HTMLUListElement;
}

export function createDiagnosticsPanelDom(): DiagnosticsPanelDom {
  const view = new DiagnosticsPanelView();
  return {
    panel: view.panel,
    setRenderStatus: (status: FormattedRenderStatus): void => {
      view.setRenderStatus(status);
    },
    onBeforeClose: (): void => {
      view.onBeforeClose();
    },
    onAfterOpen: (): void => {
      view.onAfterOpen();
    },
  };
}

class DiagnosticsPanelView implements DiagnosticsPanelDom {
  public readonly panel: HTMLElement;

  readonly #elements: DiagnosticsPanelElements;

  #savedScrollTop = 0;
  #open = false;
  #passesHidden = true;
  #pendingStatus: FormattedRenderStatus | undefined = undefined;
  #lastViewport: ViewportTelemetry | undefined = undefined;
  #passItems: readonly PassBadgeElements[] = [];

  constructor() {
    this.#elements = buildDiagnosticsPanelElements();
    this.panel = this.#elements.panel;
  }

  public setRenderStatus(status: FormattedRenderStatus): void {
    if (!this.#open) {
      this.#pendingStatus = status;
      return;
    }
    this.#applyRenderStatus(status);
  }

  public onBeforeClose(): void {
    this.#open = false;
    this.#savedScrollTop = this.#elements.body.scrollTop;
  }

  public onAfterOpen(): void {
    this.#open = true;
    if (this.#pendingStatus) {
      const pending = this.#pendingStatus;
      this.#pendingStatus = undefined;
      this.#applyRenderStatus(pending);
    }
    this.#elements.body.scrollTop = this.#savedScrollTop;
  }

  #applyRenderStatus(status: FormattedRenderStatus): void {
    this.#syncViewport(status.viewport);
    setTextIfChanged(this.#elements.renderStatusValue, status.progress.ariaValueText);
    this.#syncPasses(status.progress.tiers);
  }

  #syncViewport(viewport: ViewportTelemetry | undefined): void {
    if (viewportTelemetryEqual(this.#lastViewport, viewport)) {
      return;
    }
    this.#lastViewport = viewport;
    if (!viewport) {
      setTextIfChanged(this.#elements.centerValue, EMPTY_VALUE_TEXT);
      setTextIfChanged(this.#elements.scaleValue, EMPTY_VALUE_TEXT);
      setTextIfChanged(this.#elements.rotationValue, EMPTY_VALUE_TEXT);
      setTextIfChanged(this.#elements.resolutionValue, EMPTY_VALUE_TEXT);
      return;
    }
    const formatted = formatViewReadout(viewport);
    setTextIfChanged(this.#elements.centerValue, formatted.centerLabel);
    setTextIfChanged(this.#elements.scaleValue, formatted.scaleLabel);
    setTextIfChanged(this.#elements.rotationValue, formatted.rotationLabel);
    setTextIfChanged(this.#elements.resolutionValue, formatted.resolutionLabel);
  }

  #syncPasses(tiers: readonly PassProgressTier[]): void {
    if (tiers.length === 0) {
      if (!this.#passesHidden) {
        this.#passesHidden = true;
        this.#elements.passesList.classList.add("hidden");
      }
      return;
    }
    if (this.#passesHidden) {
      this.#passesHidden = false;
      this.#elements.passesList.classList.remove("hidden");
    }
    if (this.#passItems.length !== tiers.length) {
      this.#passItems = rebuildPassItems(this.#elements.passesList, tiers.length);
    }
    for (let index = 0; index < tiers.length; index += 1) {
      const tier = tiers[index];
      const item = this.#passItems[index];
      assert(tier !== undefined && item !== undefined, "Pass badge elements must match tier count");
      syncPassBadge(item, tier);
    }
  }
}

function syncPassBadge(item: PassBadgeElements, tier: PassProgressTier): void {
  setTextIfChanged(item.label, tier.label);
  setTextIfChanged(item.percent, `${tier.percent.toString()}%`);
  const progressText = `${(tier.ratio * 100).toFixed(1)}%`;
  if (item.progressText !== progressText) {
    item.progressText = progressText;
    item.root.style.setProperty("--pass-progress", progressText);
  }
  const complete = tier.percent === 100;
  if (item.complete !== complete) {
    item.complete = complete;
    item.root.classList.toggle("complete", complete);
  }
  const active = tier.ratio > 0 && tier.percent < 100;
  if (item.active !== active) {
    item.active = active;
    item.root.classList.toggle("active", active);
  }
}

function viewportTelemetryEqual(
  left: ViewportTelemetry | undefined,
  right: ViewportTelemetry | undefined,
): boolean {
  if (left === right) {
    return true;
  }
  if (!left || !right) {
    return false;
  }
  return (
    left.width === right.width
    && left.height === right.height
    && Object.is(left.pose.centerX, right.pose.centerX)
    && Object.is(left.pose.centerY, right.pose.centerY)
    && Object.is(left.pose.scaleInv, right.pose.scaleInv)
    && Object.is(left.pose.rotation, right.pose.rotation)
  );
}

function setTextIfChanged(element: HTMLElement, text: string): void {
  if (element.textContent !== text) {
    element.textContent = text;
  }
}

function buildDiagnosticsPanelElements(): DiagnosticsPanelElements {
  const panel = document.createElement("section");
  panel.id = "diagnostics-panel";
  panel.classList.add("ui-panel", "floating-panel", "diagnostics-panel", "hidden");
  panel.setAttribute("aria-label", "Diagnostics");

  const body = document.createElement("div");
  body.classList.add("diagnostics-body");
  body.tabIndex = 0;
  body.setAttribute("role", "group");
  body.setAttribute("aria-label", "Diagnostics details");

  const viewportSection = buildViewportSection();
  const renderSection = buildRenderSection();

  body.append(viewportSection.fieldset, renderSection.fieldset);
  panel.append(body);
  return {
    panel,
    body,
    centerValue: viewportSection.centerValue,
    scaleValue: viewportSection.scaleValue,
    rotationValue: viewportSection.rotationValue,
    resolutionValue: viewportSection.resolutionValue,
    renderStatusValue: renderSection.renderStatusValue,
    passesList: renderSection.passesList,
  };
}

function buildViewportSection(): {
  readonly fieldset: HTMLFieldSetElement;
  readonly centerValue: HTMLElement;
  readonly scaleValue: HTMLElement;
  readonly rotationValue: HTMLElement;
  readonly resolutionValue: HTMLElement;
} {
  const fieldset = createSectionFieldset("Viewport");
  const list = document.createElement("dl");
  list.classList.add("diagnostics-list");

  const center = buildRow("Center", "diagnostics-center", EMPTY_VALUE_TEXT);
  const scale = buildRow("Scale", "diagnostics-scale", EMPTY_VALUE_TEXT);
  const rotation = buildRow("Angle", "diagnostics-rotation", EMPTY_VALUE_TEXT);
  const resolution = buildRow("Resolution", "diagnostics-resolution", EMPTY_VALUE_TEXT);

  list.append(center.row, scale.row, rotation.row, resolution.row);
  fieldset.append(list);
  return {
    fieldset,
    centerValue: center.value,
    scaleValue: scale.value,
    rotationValue: rotation.value,
    resolutionValue: resolution.value,
  };
}

function buildRenderSection(): {
  readonly fieldset: HTMLFieldSetElement;
  readonly renderStatusValue: HTMLElement;
  readonly passesList: HTMLUListElement;
} {
  const fieldset = createSectionFieldset("Render");
  const list = document.createElement("dl");
  list.classList.add("diagnostics-list");

  const status = buildRow("Status", "diagnostics-render-status", IDLE_STATUS_TEXT);
  list.append(status.row);

  const passesList = document.createElement("ul");
  passesList.classList.add("diagnostics-passes", "hidden");
  passesList.setAttribute("aria-label", "Sampling passes");

  fieldset.append(list, passesList);
  return {
    fieldset,
    renderStatusValue: status.value,
    passesList,
  };
}

function createSectionFieldset(title: string): HTMLFieldSetElement {
  const fieldset = document.createElement("fieldset");
  fieldset.classList.add("settings-group");
  const legend = document.createElement("legend");
  legend.textContent = title;
  fieldset.append(legend);
  return fieldset;
}

function buildRow(
  labelText: string,
  valueClass: string,
  initialText: string,
): {
  readonly row: HTMLDivElement;
  readonly value: HTMLElement;
} {
  const row = document.createElement("div");
  row.classList.add("diagnostics-row");

  const term = document.createElement("dt");
  term.classList.add("diagnostics-label");
  term.textContent = labelText;

  const value = document.createElement("dd");
  value.classList.add("diagnostics-value", valueClass);
  value.textContent = initialText;

  row.append(term, value);
  return { row, value };
}

function rebuildPassItems(
  container: HTMLUListElement,
  count: number,
): readonly PassBadgeElements[] {
  const items: PassBadgeElements[] = [];
  for (let index = 0; index < count; index += 1) {
    const root = document.createElement("li");
    root.classList.add("diagnostics-pass");
    root.style.setProperty("--pass-progress", "0.0%");

    const label = document.createElement("span");
    label.classList.add("diagnostics-pass-label");

    const percent = document.createElement("span");
    percent.classList.add("diagnostics-pass-percent");

    root.append(label, percent);
    items.push({ root, label, percent, progressText: "0.0%", complete: false, active: false });
  }
  container.replaceChildren(...items.map(item => item.root));
  return items;
}
