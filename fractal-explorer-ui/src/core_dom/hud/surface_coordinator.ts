import { assert } from "../../core_protocol/assert.ts";

export interface PanelSurfaceSpec {
  readonly id: string;
  readonly button: HTMLButtonElement;
  readonly panel: HTMLElement;
  readonly scrollContainer?: HTMLElement | undefined;
}

export interface DialogSurfaceSpec {
  readonly id: string;
  readonly dialog: HTMLDialogElement;
  readonly trigger?: HTMLButtonElement | undefined;
}

interface RegisteredPanel extends PanelSurfaceSpec {
  savedScrollTop: number;
}

interface RegisteredDialog extends DialogSurfaceSpec {
  restoreTarget: HTMLElement | undefined;
}

export class HudSurfaceCoordinator {
  readonly #panels = new Map<string, RegisteredPanel>();
  readonly #dialogs = new Map<string, RegisteredDialog>();
  readonly #abort = new AbortController();
  #activePanel: RegisteredPanel | undefined = undefined;

  constructor() {
    globalThis.addEventListener(
      "keydown",
      (event: KeyboardEvent) => {
        this.#handleKeyDown(event);
      },
      { signal: this.#abort.signal },
    );
  }

  public registerPanel(spec: PanelSurfaceSpec): void {
    const isDuplicate = this.#panels.has(spec.id);
    assert(!isDuplicate, `Duplicate panel surface id: ${spec.id}`);
    this.#panels.set(spec.id, { ...spec, savedScrollTop: 0 });
    setTriggerExpanded(spec.button, false);
    spec.panel.classList.add("hidden");

    spec.button.addEventListener(
      "click",
      () => {
        this.togglePanel(spec.id);
      },
      { signal: this.#abort.signal },
    );
  }

  public registerDialog(spec: DialogSurfaceSpec): void {
    const isDuplicate = this.#dialogs.has(spec.id);
    assert(!isDuplicate, `Duplicate dialog surface id: ${spec.id}`);
    const entry: RegisteredDialog = { ...spec, restoreTarget: undefined };
    this.#dialogs.set(spec.id, entry);
    if (spec.trigger) {
      setTriggerExpanded(spec.trigger, spec.dialog.open);
      spec.trigger.addEventListener(
        "click",
        () => {
          this.toggleDialog(spec.id, spec.trigger);
        },
        { signal: this.#abort.signal },
      );
    }

    spec.dialog.addEventListener(
      "click",
      (event: MouseEvent) => {
        if (event.target === spec.dialog && spec.dialog.open) {
          spec.dialog.close();
        }
      },
      { signal: this.#abort.signal },
    );
    spec.dialog.addEventListener(
      "close",
      () => {
        this.#handleDialogClosed(entry);
      },
      { signal: this.#abort.signal },
    );
  }

  public togglePanel(id: string): void {
    if (this.#activePanel?.id === id) {
      this.closeActivePanel(isFocusInside(this.#activePanel.panel));
      return;
    }
    this.openPanel(id);
  }

  public openPanel(id: string): void {
    const spec = this.#panels.get(id);
    assert(spec, `Unknown panel surface id: ${id}`);
    if (this.#activePanel?.id === id) {
      return;
    }
    const previousHadFocus =
      this.#activePanel !== undefined && isFocusInside(this.#activePanel.panel);
    if (this.#activePanel !== undefined) {
      this.closeActivePanel(false);
    }
    spec.panel.classList.remove("hidden");
    if (spec.scrollContainer) {
      spec.scrollContainer.scrollTop = spec.savedScrollTop;
    }
    setTriggerExpanded(spec.button, true);
    this.#activePanel = spec;
    if (previousHadFocus) {
      spec.button.focus();
    }
  }

  public closeActivePanel(restoreFocus: boolean): void {
    const active = this.#activePanel;
    if (active === undefined) {
      return;
    }
    this.#activePanel = undefined;
    // Capture scroll position before display: none discards the panel's scroll box.
    if (active.scrollContainer) {
      active.savedScrollTop = active.scrollContainer.scrollTop;
    }
    // Move or blur focus inside the panel before applying display: none so focused inputs fire
    // blur and commit/revert cleanly under HTML focus-fixup rules.
    if (restoreFocus) {
      active.button.focus();
    } else {
      blurFocusedDescendant(active.panel);
    }
    active.panel.classList.add("hidden");
    setTriggerExpanded(active.button, false);
  }

  public toggleDialog(id: string, opener?: HTMLElement): void {
    const entry = this.#dialogs.get(id);
    assert(entry, `Unknown dialog surface id: ${id}`);
    if (entry.dialog.open) {
      entry.dialog.close();
      return;
    }
    entry.restoreTarget = resolveFocusRestoreTarget(opener, entry.trigger);
    if (entry.trigger) {
      setTriggerExpanded(entry.trigger, true);
    }
    entry.dialog.showModal();
  }

  public hasOpenModal(): boolean {
    for (const entry of this.#dialogs.values()) {
      if (entry.dialog.open) {
        return true;
      }
    }
    return false;
  }

  public dispose(): void {
    this.#abort.abort();
    this.#panels.clear();
    this.#dialogs.clear();
    this.#activePanel = undefined;
  }

  #handleKeyDown(event: KeyboardEvent): void {
    if (event.key !== "Escape" || event.defaultPrevented || this.hasOpenModal()) {
      return;
    }
    if (this.#activePanel !== undefined) {
      event.preventDefault();
      this.closeActivePanel(true);
    }
  }

  #handleDialogClosed(entry: RegisteredDialog): void {
    if (entry.trigger) {
      setTriggerExpanded(entry.trigger, false);
    }
    const target = entry.restoreTarget ?? entry.trigger;
    entry.restoreTarget = undefined;
    target?.focus();
  }
}

function isFocusInside(panel: HTMLElement): boolean {
  const active = document.activeElement;
  return active instanceof HTMLElement && panel.contains(active);
}

function blurFocusedDescendant(panel: HTMLElement): void {
  const active = document.activeElement;
  if (active instanceof HTMLElement && panel.contains(active)) {
    active.blur();
  }
}

function setTriggerExpanded(button: HTMLButtonElement, expanded: boolean): void {
  button.classList.toggle("active", expanded);
  button.setAttribute("aria-expanded", String(expanded));
}

function resolveFocusRestoreTarget(
  explicitOpener: HTMLElement | undefined,
  fallbackTrigger: HTMLButtonElement | undefined,
): HTMLElement | undefined {
  if (explicitOpener) {
    return explicitOpener;
  }
  const active = document.activeElement;
  if (
    active instanceof HTMLElement
    && active !== document.body
    && active !== document.documentElement
  ) {
    return active;
  }
  return fallbackTrigger;
}
