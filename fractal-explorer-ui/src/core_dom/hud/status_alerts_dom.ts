export const STATUS_TOAST_DURATION_MS = 2_500;

export interface PersistentActionNotice {
  readonly show: (text: string, actionLabel: string) => void;
  readonly hide: () => void;
}

export interface StatusAlertsOptions {
  readonly onActionClick?: (() => void) | undefined;
  readonly onVisibilityChange?: (() => void) | undefined;
  readonly scheduleTimeout?: ((callback: () => void, delayMs: number) => number) | undefined;
  readonly cancelTimeout?: ((id: number) => void) | undefined;
}

export interface StatusAlertsDom {
  readonly element: HTMLDivElement;
  readonly liveRegion: HTMLSpanElement;
  readonly actionNotice: PersistentActionNotice;
  readonly showDismissibleNotice: (text: string) => void;
  readonly showToast: (text: string) => void;
  readonly announceProgress: (message: string) => void;
  readonly clearProgressAnnouncement: () => void;
  readonly hasVisibleAlert: () => boolean;
  readonly dispose: () => void;
}

interface StatusAlertElements {
  readonly liveRegion: HTMLSpanElement;
  readonly container: HTMLDivElement;
  readonly notice: HTMLDivElement;
  readonly noticeText: HTMLSpanElement;
  readonly actionButton: HTMLButtonElement;
  readonly dismissButton: HTMLButtonElement;
  readonly toast: HTMLDivElement;
}

type PersistentNoticeMode = "none" | "action" | "dismissible";
type LiveRegionOwner = "none" | "notice" | "toast" | "progress";

export function createStatusAlertsDom(options?: StatusAlertsOptions): StatusAlertsDom {
  return new StatusAlertsView(options);
}

class StatusAlertsView implements StatusAlertsDom {
  public readonly element: HTMLDivElement;
  public readonly liveRegion: HTMLSpanElement;
  public readonly actionNotice: PersistentActionNotice;

  readonly #elements: StatusAlertElements;
  readonly #abort = new AbortController();
  readonly #onVisibilityChange: (() => void) | undefined;
  readonly #scheduleTimeout: (callback: () => void, delayMs: number) => number;
  readonly #cancelTimeout: (id: number) => void;

  #noticeMode: PersistentNoticeMode = "none";
  #liveRegionOwner: LiveRegionOwner = "none";
  #toastTimer: number | undefined = undefined;

  constructor(options?: StatusAlertsOptions) {
    this.#onVisibilityChange = options?.onVisibilityChange;
    this.#scheduleTimeout =
      options?.scheduleTimeout ?? ((callback, delayMs) => globalThis.setTimeout(callback, delayMs));
    this.#cancelTimeout =
      options?.cancelTimeout
      ?? (id => {
        globalThis.clearTimeout(id);
      });
    this.#elements = buildAlertElements();
    this.element = this.#elements.container;
    this.liveRegion = this.#elements.liveRegion;

    this.actionNotice = {
      show: (text: string, actionLabel: string): void => {
        this.#showActionNotice(text, actionLabel);
      },
      hide: (): void => {
        if (this.#noticeMode === "action") {
          this.#clearNotice();
        }
      },
    };

    const { signal } = this.#abort;
    this.#elements.actionButton.addEventListener(
      "click",
      () => {
        options?.onActionClick?.();
      },
      { signal },
    );
    this.#elements.dismissButton.addEventListener(
      "click",
      () => {
        if (this.#noticeMode === "dismissible") {
          this.#clearNotice();
        }
      },
      { signal },
    );
  }

  public showDismissibleNotice(text: string): void {
    this.#noticeMode = "dismissible";
    if (this.#elements.noticeText.textContent !== text) {
      this.#elements.noticeText.textContent = text;
    }
    this.#elements.actionButton.classList.add("hidden");
    this.#elements.dismissButton.classList.remove("hidden");
    this.#elements.notice.classList.remove("hidden");
    this.#announce("notice", text);
    this.#syncVisibility();
  }

  public showToast(text: string): void {
    this.#clearToastTimer();
    this.#elements.toast.textContent = text;
    this.#elements.toast.classList.remove("hidden");
    this.#announce("toast", text);
    this.#toastTimer = this.#scheduleTimeout(() => {
      this.#toastTimer = undefined;
      this.#clearAnnouncementIfOwner("toast");
      this.#elements.toast.classList.add("hidden");
      this.#elements.toast.textContent = "";
      this.#syncVisibility();
    }, STATUS_TOAST_DURATION_MS);
    this.#syncVisibility();
  }

  public announceProgress(message: string): void {
    if (this.#noticeMode !== "none") {
      return;
    }
    this.#announce("progress", message);
  }

  public clearProgressAnnouncement(): void {
    this.#clearAnnouncementIfOwner("progress");
  }

  public hasVisibleAlert(): boolean {
    return this.#noticeMode !== "none" || this.#toastTimer !== undefined;
  }

  public dispose(): void {
    this.#clearToastTimer();
    this.#abort.abort();
  }

  #showActionNotice(text: string, actionLabel: string): void {
    this.#noticeMode = "action";
    if (this.#elements.noticeText.textContent !== text) {
      this.#elements.noticeText.textContent = text;
    }
    if (this.#elements.actionButton.textContent !== actionLabel) {
      this.#elements.actionButton.textContent = actionLabel;
    }
    this.#elements.dismissButton.classList.add("hidden");
    this.#elements.actionButton.classList.remove("hidden");
    this.#elements.notice.classList.remove("hidden");
    this.#announce("notice", text);
    this.#syncVisibility();
  }

  #clearNotice(): void {
    this.#noticeMode = "none";
    this.#elements.notice.classList.add("hidden");
    this.#clearAnnouncementIfOwner("notice");
    this.#syncVisibility();
  }

  #syncVisibility(): void {
    this.#elements.container.classList.toggle("hidden", !this.hasVisibleAlert());
    this.#onVisibilityChange?.();
  }

  #announce(owner: Exclude<LiveRegionOwner, "none">, message: string): void {
    this.#liveRegionOwner = owner;
    if (this.#elements.liveRegion.textContent !== message) {
      this.#elements.liveRegion.textContent = message;
    }
  }

  #clearAnnouncementIfOwner(owner: Exclude<LiveRegionOwner, "none">): void {
    if (this.#liveRegionOwner !== owner) {
      return;
    }
    this.#liveRegionOwner = "none";
    this.#elements.liveRegion.textContent = "";
  }

  #clearToastTimer(): void {
    if (this.#toastTimer !== undefined) {
      this.#cancelTimeout(this.#toastTimer);
      this.#toastTimer = undefined;
    }
  }
}

function buildAlertElements(): StatusAlertElements {
  // Keep the single ARIA live region permanently mounted (never display: none) so assistive
  // technology announces hidden -> visible milestones reliably without per-pass tick spam.
  const liveRegion = document.createElement("span");
  liveRegion.classList.add("sr-only");
  liveRegion.setAttribute("role", "status");
  liveRegion.setAttribute("aria-live", "polite");
  liveRegion.setAttribute("aria-atomic", "true");

  const container = document.createElement("div");
  container.classList.add("ui-panel", "status-bar-alerts", "hidden");

  const notice = document.createElement("div");
  notice.classList.add("status-bar-notice", "hidden");

  const icon = document.createElement("span");
  icon.classList.add("status-bar-notice-icon");
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = "\u26a0\ufe0f";

  const noticeText = document.createElement("span");
  noticeText.classList.add("status-bar-notice-text");

  const actionButton = document.createElement("button");
  actionButton.type = "button";
  actionButton.classList.add("ui-interactive", "status-bar-action", "hidden");

  const dismissButton = document.createElement("button");
  dismissButton.type = "button";
  dismissButton.classList.add("ui-interactive", "status-bar-dismiss", "hidden");
  dismissButton.ariaLabel = "Dismiss notice";
  dismissButton.textContent = "\u2715";

  notice.append(icon, noticeText, actionButton, dismissButton);

  const toast = document.createElement("div");
  toast.classList.add("status-bar-toast", "hidden");

  container.append(notice, toast);

  return {
    liveRegion,
    container,
    notice,
    noticeText,
    actionButton,
    dismissButton,
    toast,
  };
}
