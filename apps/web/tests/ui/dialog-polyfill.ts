// jsdom has <dialog> but neither showModal() nor <form method="dialog">: this stands in for the parts the native
// confirmation dialog (components/ui/confirm-dialog.tsx) relies on, as the HTML spec describes them. showModal() opens
// the dialog and focuses its [autofocus] control; close(value) sets returnValue, closes it, returns focus to the
// element that had it before and fires `close`; submitting a <form method="dialog"> closes its dialog with the
// submitter's value; pressEscape() fires `cancel` and closes it the way the Escape key does.

type DialogState = { opener: HTMLElement | null };
const state = new WeakMap<HTMLDialogElement, DialogState>();

export function installDialogPolyfill(): void {
  const proto = HTMLDialogElement.prototype as HTMLDialogElement & { __hzPolyfilled?: boolean };
  if (proto.__hzPolyfilled || typeof proto.showModal === "function") return;
  proto.__hzPolyfilled = true;

  proto.showModal = function showModal(this: HTMLDialogElement) {
    if (this.open) return;
    const active = document.activeElement;
    state.set(this, { opener: active instanceof HTMLElement && active !== document.body ? active : null });
    this.setAttribute("open", "");
    const target = this.querySelector<HTMLElement>("[autofocus]") ?? this;
    target.focus();
  };

  proto.close = function close(this: HTMLDialogElement, value?: string) {
    if (!this.open) return;
    if (value !== undefined) this.returnValue = value;
    this.removeAttribute("open");
    state.get(this)?.opener?.focus();
    this.dispatchEvent(new Event("close"));
  };

  document.addEventListener("submit", (event) => {
    const form = event.target as HTMLFormElement;
    if (form.getAttribute("method") !== "dialog") return;
    event.preventDefault();
    const submitter = (event as SubmitEvent).submitter as HTMLButtonElement | null;
    form.closest("dialog")?.close(submitter?.value ?? "");
  });
}

/** Escape on an open modal dialog: `cancel`, then close without a return value unless the cancel was prevented. */
export function pressEscape(dialog: HTMLDialogElement): void {
  const cancel = new Event("cancel", { cancelable: true });
  if (dialog.dispatchEvent(cancel)) dialog.close();
}

/** Clicks the dialog's button with this value (`cancel` or `confirm` in the confirmation dialog). */
export function clickDialogButton(dialog: HTMLDialogElement, value: string): void {
  const button = dialog.querySelector<HTMLButtonElement>(`form[method="dialog"] button[value="${value}"]`);
  if (!button) throw new Error(`no dialog button with value ${value}`);
  button.click();
}
