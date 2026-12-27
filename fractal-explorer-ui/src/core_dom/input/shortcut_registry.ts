export const KEYBOARD_PAN_FRACTION = 0.1;
export const KEYBOARD_ZOOM_STEP: number = Math.LN2 * 0.5;
export const KEYBOARD_ROTATION_STEP: number = Math.PI / 12;

export const SHORTCUT_TOGGLE_KEY = "?";
export const PRESETS_TOGGLE_KEY_LOWER = "p";
export const PRESETS_TOGGLE_KEY_UPPER = "P";
export const DIAGNOSTICS_TOGGLE_KEY_LOWER = "d";
export const DIAGNOSTICS_TOGGLE_KEY_UPPER = "D";
export const RESET_VIEW_KEY_LOWER = "r";
export const RESET_VIEW_KEY_UPPER = "R";
export const RESET_VIEW_HOME_KEY = "Home";

export type CanvasNavigationAction =
  | { readonly kind: "pan"; readonly panX: number; readonly panY: number }
  | { readonly kind: "zoom"; readonly logScale: number }
  | { readonly kind: "rotate"; readonly deltaRotation: number };

export interface ShortcutEntry {
  readonly keys: readonly string[];
  readonly description: string;
}

export interface ShortcutSection {
  readonly title: string;
  readonly entries: readonly ShortcutEntry[];
}

export const CANVAS_NAVIGATION_ACTIONS: ReadonlyMap<string, CanvasNavigationAction> = new Map<
  string,
  CanvasNavigationAction
>([
  ["ArrowLeft", { kind: "pan", panX: 1, panY: 0 }],
  ["ArrowRight", { kind: "pan", panX: -1, panY: 0 }],
  ["ArrowUp", { kind: "pan", panX: 0, panY: 1 }],
  ["ArrowDown", { kind: "pan", panX: 0, panY: -1 }],
  ["+", { kind: "zoom", logScale: KEYBOARD_ZOOM_STEP }],
  ["=", { kind: "zoom", logScale: KEYBOARD_ZOOM_STEP }],
  ["-", { kind: "zoom", logScale: -KEYBOARD_ZOOM_STEP }],
  ["_", { kind: "zoom", logScale: -KEYBOARD_ZOOM_STEP }],
  ["[", { kind: "rotate", deltaRotation: -KEYBOARD_ROTATION_STEP }],
  ["]", { kind: "rotate", deltaRotation: KEYBOARD_ROTATION_STEP }],
]);

export const SHORTCUT_SECTIONS: readonly ShortcutSection[] = [
  {
    title: "Keyboard",
    entries: [
      { keys: ["←", "→", "↑", "↓"], description: "Pan viewport" },
      { keys: ["+", "="], description: "Zoom in around center" },
      { keys: ["-", "_"], description: "Zoom out around center" },
      { keys: ["["], description: "Rotate view counter-clockwise (15°)" },
      { keys: ["]"], description: "Rotate view clockwise (15°)" },
      { keys: [RESET_VIEW_KEY_UPPER, RESET_VIEW_HOME_KEY], description: "Reset view" },
      { keys: [PRESETS_TOGGLE_KEY_UPPER], description: "Toggle preset gallery" },
      { keys: [DIAGNOSTICS_TOGGLE_KEY_UPPER], description: "Toggle diagnostics panel" },
      { keys: [SHORTCUT_TOGGLE_KEY], description: "Toggle shortcuts dialog" },
      { keys: ["Esc"], description: "Cancel marquee or close open dialog / panel" },
    ],
  },
  {
    title: "Mouse & Touchpad",
    entries: [
      { keys: ["Drag"], description: "Pan viewport" },
      { keys: ["Scroll", "Pinch"], description: "Zoom anchored at cursor" },
      { keys: ["Double-click"], description: "Zoom in 2× at cursor" },
      { keys: ["Alt + Double-click"], description: "Zoom out 2× at cursor" },
      { keys: ["Shift + Drag"], description: "Marquee box zoom" },
      { keys: ["Ctrl + Drag"], description: "Rotate view around center" },
    ],
  },
  {
    title: "Touch",
    entries: [
      { keys: ["1-finger drag"], description: "Pan viewport" },
      { keys: ["2-finger pinch / twist"], description: "Zoom, pan, and rotate" },
      { keys: ["Double-tap"], description: "Zoom in 2× at tap point" },
      { keys: ["2-finger tap"], description: "Zoom out 2× at midpoint" },
    ],
  },
];
