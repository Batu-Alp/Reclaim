// Checks shared by the keyboard shortcuts.

/** The window behind a dialog must not react to keys. */
export const isDialogOpen = () => document.querySelector("dialog[open]") !== null;

/** True in fields where keys edit text or change the choice. */
export const isTyping = ({ target }: KeyboardEvent) =>
  target instanceof HTMLElement && target.matches("input:not([type=checkbox]), select, textarea");
