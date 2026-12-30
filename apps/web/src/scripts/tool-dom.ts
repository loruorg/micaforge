/** Small helpers that the free tools share. */
export function need<T extends Element>(selector: string, type: new () => T, root: ParentNode = document): T {
  const found = root.querySelector(selector);
  if (!(found instanceof type)) throw new Error(`the page has no ${selector}`);
  return found;
}

/** An element with text or children. Text is never read as HTML. */
export function el(tag: string, attributes: Record<string, string> = {}, ...children: (Node | string)[]): HTMLElement {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  node.append(...children);
  return node;
}

export function table(label: string, head: { text: string; num?: boolean }[], rows: (Node | string)[][]): HTMLElement {
  const cls = (i: number): Record<string, string> => (head[i]?.num ? { class: "is-num" } : {});
  return el(
    "div",
    { class: "ref-scroll", tabindex: "0", role: "region", "aria-label": label },
    el(
      "table",
      { class: "ref-table" },
      el("thead", {}, el("tr", {}, ...head.map((h, i) => el("th", { scope: "col", ...cls(i) }, h.text)))),
      el("tbody", {}, ...rows.map((row) => el("tr", {}, ...row.map((cell, i) => (i === 0 ? el("th", { scope: "row" }, cell) : el("td", cls(i), cell)))))),
    ),
  );
}

/** Copies `text()` and says so on the button for a moment. */
export function copyButton(button: HTMLButtonElement, text: () => string): void {
  const label = button.textContent ?? "Copy";
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text());
      button.textContent = "Copied";
    } catch {
      button.textContent = "Select the text to copy it";
    }
    setTimeout(() => (button.textContent = label), 1600);
  });
}

/** Marks the tool as ready for a script that fills its fields. */
export const ready = (): void => {
  document.documentElement.dataset.tool = "ready";
};
