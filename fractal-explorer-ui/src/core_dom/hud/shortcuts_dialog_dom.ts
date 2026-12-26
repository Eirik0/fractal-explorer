import { type ShortcutEntry, type ShortcutSection } from "../input/shortcut_registry.ts";

export function createShortcutsDialog(
  sections: readonly ShortcutSection[],
  signal?: AbortSignal,
): HTMLDialogElement {
  const dialog = document.createElement("dialog");
  dialog.id = "shortcuts-dialog";
  dialog.classList.add("ui-panel", "modal-dialog");
  dialog.setAttribute("aria-labelledby", "shortcuts-dialog-title");

  const title = document.createElement("h2");
  title.id = "shortcuts-dialog-title";
  title.classList.add("dialog-title");
  title.textContent = "Keyboard & Gesture Shortcuts";

  const closeButton = document.createElement("button");
  closeButton.type = "button";
  closeButton.classList.add("ui-interactive", "dialog-close");
  closeButton.ariaLabel = "Close shortcuts";
  closeButton.textContent = "\u2715";
  closeButton.addEventListener(
    "click",
    () => {
      dialog.close();
    },
    signal ? { signal } : undefined,
  );

  const header = document.createElement("header");
  header.classList.add("dialog-header");
  header.append(title, closeButton);

  const body = document.createElement("div");
  body.classList.add("dialog-body", "shortcuts-sections");
  body.tabIndex = 0;
  body.setAttribute("role", "region");
  body.setAttribute("aria-labelledby", title.id);
  for (const section of sections) {
    body.append(createShortcutSection(section));
  }

  const surface = document.createElement("div");
  surface.classList.add("dialog-surface");
  surface.append(header, body);
  dialog.append(surface);

  return dialog;
}

function createShortcutSection(section: ShortcutSection): HTMLElement {
  const container = document.createElement("section");
  container.classList.add("shortcuts-section");

  const heading = document.createElement("h3");
  heading.classList.add("shortcuts-heading");
  heading.textContent = section.title;

  const list = document.createElement("dl");
  list.classList.add("shortcuts-list");
  for (const entry of section.entries) {
    list.append(createShortcutRow(entry));
  }

  container.append(heading, list);
  return container;
}

function createShortcutRow(entry: ShortcutEntry): HTMLDivElement {
  const row = document.createElement("div");
  row.classList.add("shortcut-row");

  const term = document.createElement("dt");
  term.classList.add("shortcut-keys");
  for (const [index, keyLabel] of entry.keys.entries()) {
    if (index > 0) {
      const separator = document.createElement("span");
      separator.classList.add("shortcut-separator");
      separator.setAttribute("aria-hidden", "true");
      separator.textContent = "/";
      term.append(separator);
    }
    const keyElement = document.createElement("kbd");
    keyElement.classList.add("shortcut-key");
    keyElement.textContent = keyLabel;
    term.append(keyElement);
  }

  const description = document.createElement("dd");
  description.classList.add("shortcut-description");
  description.textContent = entry.description;

  row.append(term, description);
  return row;
}
