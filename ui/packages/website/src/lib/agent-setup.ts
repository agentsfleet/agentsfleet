import { AI_APPS, aiAppValue, readResource } from "@agentsfleet/design-system/ai-setup";

export function bindSetup(root: Document) {
  for (const button of root.querySelectorAll<HTMLButtonElement>("button[data-copy]")) {
    button.hidden = false;
    button.onclick = async () => {
      const text = button.parentElement?.previousElementSibling?.textContent;
      const status = button.nextElementSibling;
      if (!text || !status) return;
      try {
        await navigator.clipboard.writeText(text);
        status.textContent = button.getAttribute("data-copy");
      } catch {
        status.textContent = "Couldn’t copy. Select the text and copy it yourself.";
      }
    };
  }
  const manual = root.querySelector<HTMLDetailsElement>("#manual");
  const options = root.querySelector<HTMLElement>("[data-options]");
  const select = options?.querySelector("select");
  const hint = options?.querySelector("[data-hint]");
  const code = options?.querySelector("code");
  if (!manual || !options || !select || !hint || !code) return;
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
      const update = () => {
        const app = AI_APPS[select.selectedIndex];
        hint.textContent = app.hint;
        code.textContent = aiAppValue(app.id, resource);
        options.querySelector('output')?.replaceChildren();
      };
      update();
      select.onchange = update;
      options.hidden = false;
      root.querySelector("[data-fallback]")?.remove();
    } catch {
      // The static CLI instructions remain available even when discovery fails.
    }
  };
}
