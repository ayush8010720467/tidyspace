/** Transient messages shown above the page, so they never push content around. */
class ToastStore {
  items = $state<{ id: number; text: string; tone: "info" | "error" }[]>([]);
  private next = 1;

  show(text: string, tone: "info" | "error" = "info", ms = 5000) {
    const id = this.next++;
    this.items = [...this.items, { id, text, tone }];
    setTimeout(() => this.dismiss(id), ms);
  }

  dismiss(id: number) {
    this.items = this.items.filter((t) => t.id !== id);
  }
}

export const toasts = new ToastStore();
