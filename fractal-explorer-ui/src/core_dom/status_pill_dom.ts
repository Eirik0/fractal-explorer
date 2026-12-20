export interface ActionStatusPill {
  readonly element: HTMLDivElement;
  readonly show: (text: string, actionLabel: string) => void;
  readonly hide: () => void;
}

export function createStatusPill(text: string, signal?: AbortSignal): HTMLDivElement {
  const pill = document.createElement("div");
  pill.classList.add("ui-panel", "status-pill");

  const icon = document.createElement("span");
  icon.classList.add("status-pill-icon");
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = "\u26a0\ufe0f";

  const label = document.createElement("span");
  label.setAttribute("role", "status");
  label.textContent = text;

  const dismiss = document.createElement("button");
  dismiss.classList.add("ui-interactive", "status-pill-dismiss");
  dismiss.type = "button";
  dismiss.ariaLabel = "Dismiss notice";
  dismiss.textContent = "\u2715";
  dismiss.addEventListener(
    "click",
    () => {
      pill.remove();
    },
    listenerOptions(signal),
  );

  pill.append(icon, label, dismiss);
  return pill;
}

export function createActionStatusPill(
  onAction: () => void,
  signal?: AbortSignal,
): ActionStatusPill {
  // Keep the ARIA live region permanently mounted (never display: none) and separate from the
  // interactive button so screen readers reliably announce hidden -> visible state changes.
  const container = document.createElement("div");
  const liveRegion = document.createElement("span");
  liveRegion.classList.add("sr-only");
  liveRegion.setAttribute("role", "status");

  const pill = document.createElement("div");
  pill.classList.add("ui-panel", "status-pill", "hidden");

  const icon = document.createElement("span");
  icon.classList.add("status-pill-icon");
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = "\u26a0\ufe0f";

  const label = document.createElement("span");
  const action = document.createElement("button");
  action.classList.add("ui-interactive", "status-pill-action");
  action.type = "button";
  action.addEventListener("click", onAction, listenerOptions(signal));

  pill.append(icon, label, action);
  container.append(liveRegion, pill);
  return {
    element: container,
    show: (text: string, actionLabel: string): void => {
      if (label.textContent !== text) {
        label.textContent = text;
      }
      if (action.textContent !== actionLabel) {
        action.textContent = actionLabel;
      }
      if (liveRegion.textContent !== text) {
        liveRegion.textContent = text;
      }
      pill.classList.remove("hidden");
    },
    hide: (): void => {
      if (liveRegion.textContent !== "") {
        liveRegion.textContent = "";
      }
      pill.classList.add("hidden");
    },
  };
}

function listenerOptions(signal: AbortSignal | undefined): AddEventListenerOptions | undefined {
  return signal ? { signal } : undefined;
}
