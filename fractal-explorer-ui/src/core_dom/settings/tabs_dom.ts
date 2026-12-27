import { assert } from "../../core_protocol/assert.ts";

export interface SettingsTabs {
  readonly saveActiveScroll: () => void;
  readonly restoreActiveScroll: () => void;
}

interface TabEntry {
  readonly button: HTMLButtonElement;
  readonly content: HTMLElement;
  savedScrollTop: number;
}

export function initializeSettingsTabs(container: HTMLElement, signal: AbortSignal): SettingsTabs {
  const tabs = queryTabEntries(container);
  const firstTab = tabs[0];
  if (!firstTab) {
    return {
      saveActiveScroll: (): void => {},
      restoreActiveScroll: (): void => {},
    };
  }

  let activeTab: TabEntry = tabs.find(tab => tab.button.classList.contains("active")) ?? firstTab;
  syncTabDom(tabs, activeTab);

  const selectTab = (nextTab: TabEntry, moveFocus: boolean): void => {
    activeTab = switchActiveTab(tabs, activeTab, nextTab, moveFocus);
  };

  for (const [index, tab] of tabs.entries()) {
    tab.button.addEventListener(
      "click",
      () => {
        selectTab(tab, false);
      },
      { signal },
    );
    tab.button.addEventListener(
      "keydown",
      (event: KeyboardEvent) => {
        if (event.altKey || event.ctrlKey || event.metaKey) {
          return;
        }
        const nextIndex = resolveNextTabIndex(event.key, index, tabs.length);
        if (nextIndex === undefined) {
          return;
        }
        const nextTab = tabs[nextIndex];
        assert(nextTab, "Resolved tab index must stay within tablist bounds");
        event.preventDefault();
        selectTab(nextTab, true);
      },
      { signal },
    );
  }

  return {
    saveActiveScroll: (): void => {
      activeTab.savedScrollTop = activeTab.content.scrollTop;
    },
    restoreActiveScroll: (): void => {
      activeTab.content.scrollTop = activeTab.savedScrollTop;
    },
  };
}

function queryTabEntries(container: HTMLElement): TabEntry[] {
  const tabButtons = container.querySelectorAll<HTMLButtonElement>(".tab-button");
  return [...tabButtons].map(button => {
    const panelId = button.getAttribute("aria-controls");
    assert(panelId, "Tab button must have an aria-controls attribute");
    const content = container.querySelector<HTMLElement>(`#${panelId}`);
    assert(content, `Content for tab #${panelId} not found`);
    return { button, content, savedScrollTop: 0 };
  });
}

function switchActiveTab(
  tabs: readonly TabEntry[],
  currentTab: TabEntry,
  nextTab: TabEntry,
  moveFocus: boolean,
): TabEntry {
  if (currentTab === nextTab) {
    if (moveFocus) {
      nextTab.button.focus();
    }
    return currentTab;
  }
  currentTab.savedScrollTop = currentTab.content.scrollTop;
  syncTabDom(tabs, nextTab);
  nextTab.content.scrollTop = nextTab.savedScrollTop;
  if (moveFocus) {
    nextTab.button.focus();
  }
  return nextTab;
}

function syncTabDom(tabs: readonly TabEntry[], activeTab: TabEntry): void {
  for (const tab of tabs) {
    const active = tab === activeTab;
    tab.button.classList.toggle("active", active);
    tab.button.setAttribute("aria-selected", String(active));
    tab.button.tabIndex = active ? 0 : -1;
    tab.content.classList.toggle("hidden", !active);
  }
}

function resolveNextTabIndex(
  key: string,
  currentIndex: number,
  tabCount: number,
): number | undefined {
  switch (key) {
    case "ArrowRight": {
      return (currentIndex + 1) % tabCount;
    }
    case "ArrowLeft": {
      return (currentIndex - 1 + tabCount) % tabCount;
    }
    case "Home": {
      return 0;
    }
    case "End": {
      return tabCount - 1;
    }
    default: {
      return undefined;
    }
  }
}
