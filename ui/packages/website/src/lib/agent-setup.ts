import { AI_APPS, aiAppValue, readResource } from "@agentsfleet/design-system/ai-setup";

export function bindSetup(root: Document) {
  const copies = new WeakMap<Element, symbol>();
  for (const button of root.querySelectorAll<HTMLButtonElement>("button[data-copy]")) {
    button.hidden = false;
    button.onclick = async () => {
      const text = button.parentElement?.previousElementSibling?.textContent;
      const status = button.nextElementSibling;
      if (!text || !status) return;
      const attempt = Symbol();
      copies.set(button, attempt);
      button.removeAttribute("data-copy-error");
      status.textContent = "";
      let copied = false;
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        // Clipboard access can be blocked or unavailable.
      }
      if (copies.get(button) !== attempt) return;
      button.toggleAttribute("data-copy-error", !copied);
      status.textContent = copied ? button.getAttribute("data-copy") : "Couldn’t copy. Select the text and copy it yourself.";
    };
  }
  const manual = root.querySelector<HTMLDetailsElement>("#manual");
  const options = root.querySelector<HTMLElement>("[data-options]");
  const choices = options?.querySelectorAll<HTMLButtonElement>("button[data-app]");
  const hint = options?.querySelector("[data-hint]");
  const code = options?.querySelector("code");
  const manualCopy = options?.querySelector("button[data-copy]");
  if (!manual || !options || !choices?.length || !hint || !code || !manualCopy) return;
  let pending: AbortController | undefined;
  root.defaultView?.addEventListener("pagehide", () => pending?.abort());
  manual.ontoggle = async () => {
    pending?.abort();
    if (!manual.open || !options.hidden) return;
    pending = new AbortController();
    const { signal } = pending;
    try {
      const result = await fetch("/agents/discovery", { credentials: "omit", signal });
      const resource = await readResource(result);
      if (signal.aborted || !resource) return;
      const update = (index: number) => {
        const app = AI_APPS[index];
        choices.forEach((choice, i) => choice.setAttribute("aria-pressed", String(i === index)));
        hint.textContent = app.hint;
        code.textContent = aiAppValue(app.id, resource);
        copies.delete(manualCopy);
        manualCopy.removeAttribute("data-copy-error");
        options.querySelector("output")?.replaceChildren();
      };
      update(0);
      choices.forEach((choice, i) => { choice.onclick = () => update(i); });
      options.hidden = false;
      root.querySelector("[data-fallback]")?.remove();
    } catch {
      // The static CLI instructions remain available even when discovery fails.
    }
  };
}
