"use client";

import type { ComponentType, ReactNode } from "react";
import type { Components, ExtraProps } from "react-markdown";
import type { StreamdownProps } from "streamdown/core";
import { createContext, lazy, memo, Suspense, useContext, useDeferredValue, useLayoutEffect, useId, useState } from "react";
import { Section, cn } from "@agentsfleet/design-system";
import Image from "next/image";
import Markdown, { defaultUrlTransform } from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { useFleetScope } from "@/components/domain/conversation/stream/FleetScope";
import { useOptionalFleetStreams } from "@/components/domain/conversation/stream/FleetStreamProvider";
import { MessageExpansion, MessagePreviewEnd } from "./MessageExpansion";
import { ReplyFile } from "./ReplyFiles";
import { CodeBlockFrame } from "@/components/assistant-ui/CodeBlock";

type MarkdownTree = Pick<NonNullable<ExtraProps["node"]>, "children">;

// Keep the streaming parser off the initial route. Saved history needs no
// incomplete-token repair, and the same elements render both paths.
const Streamdown = lazy<ComponentType<StreamdownProps>>(() => import("streamdown/core").then(
  module => ({default: module.Streamdown}),
  // A stale or unavailable chunk must leave the conversation and composer usable.
  () => ({default: SavedReply}),
));
// No raw HTML parser for untrusted messages. Keep react-markdown's URL policy.
const REPLY_PLUGINS = [() => (tree: MarkdownTree, file: {toString(): string}) => {
  const source = file.toString();
  if (source.endsWith("\n")) return;
  let node = tree.children.at(-1);
  while (node?.type === "element" && node.position?.end.offset === source.length) {
    const text = node.children[0];
    if (node.tagName === "code" && text?.type === "text" && text.value.endsWith("\n")) {
      // Markdown appends a newline to nonempty code. An open fence has exactly
      // one source line beyond its code lines (the opening delimiter).
      const {start, end} = node.position;
      if (end.line - start.line === text.value.split("\n").length - 1) text.value = text.value.slice(0, -1);
      return;
    }
    node = node.children.findLast(child => child.type === "element");
  }
}];

/** Set by `pre`, so a fenced block's `code` does not also render as a chip. */
const Fenced = createContext(false);
const StandaloneFence = createContext(false);
const DocumentId = createContext("");
const Linked = createContext(false);

// Module scope, so a finished block's props never change identity under it.
const REMARK_PLUGINS = [remarkGfm];
const PRESERVE_BREAKS_PLUGINS = [remarkGfm, remarkBreaks];

// Workspace paths are guest references. Never navigate to them on the dashboard origin.
function workspaceRef(path: string | undefined) {
  return !!path && /^\/workspace(?:[/?#]|$|%2f)/i.test(path);
}

// Remote images can identify the reader even without a referrer. A linked
// image already has a destination, so keep its label inside that link.
function RemoteImage({src, alt, title}: {src: string; alt: string; title?: string}) {
  const linked = useContext(Linked);
  const [state, setState] = useState<"idle" | "load" | "failed">("idle");
  if (linked || state === "failed") return <span>{alt}</span>;
  if (state === "idle") return <button type="button" className="text-primary underline underline-offset-2"
    onClick={() => setState("load")}>Load image · {alt}</button>;
  return <Image src={src} alt={alt} title={title} referrerPolicy="no-referrer" unoptimized width={800} height={450}
    onError={() => setState("failed")} className="h-auto w-auto max-w-full" />;
}

// Scope GFM fragment targets to one message. Generated IDs repeat across turns.
const COMPONENTS = {
  img: ({src, alt, title}) => typeof src === "string" && /^https?:\/\//i.test(src)
    ? <RemoteImage key={src} src={src} alt={alt || "Image"} title={title} />
    : <span>{alt || "Image"}</span>,
  ul: ({ children, className }) => {
    const isTaskList = className?.split(/\s+/).includes("contains-task-list") ?? false;
    return (
      <ul className={isTaskList ? "contains-task-list list-none space-y-md ps-0" : "list-disc space-y-md ps-[1.4em]"}>
        {children}
      </ul>
    );
  },
  ol: ({ children, start, className }) => <ol start={start} className={cn("list-decimal space-y-md ps-[1.4em]", className)}>{children}</ol>,
  li: function Item({children, id, className}) {
    const scope = useContext(DocumentId);
    const isTaskItem = className?.split(/\s+/).includes("task-list-item") ?? false;
    const itemClass = isTaskItem
      ? "task-list-item list-none space-y-xs leading-conversation"
      : className || "space-y-xs leading-conversation";
    return <li id={id && scope + id} className={itemClass}>{children}</li>;
  },
  input: ({ type, checked, disabled }) => (
    <input
      type={type}
      checked={checked}
      disabled={disabled}
      className="fleet-markdown-checkbox"
    />
  ),
  h2: function Heading({children, id, className}) {
    const scope = useContext(DocumentId);
    return <h2 id={id && scope + id} className={className}>{children}</h2>;
  },
  blockquote: ({ children }) => (
    <blockquote className="border-l-2 border-border pl-md text-muted-foreground">
      {children}
    </blockquote>
  ),
  a: function Link(this: void, {children, href, id, title, "aria-label": label, "aria-describedby": description}) {
    const scope = useContext(DocumentId);
    if (!href || workspaceRef(href)) return <span>{children}</span>;
    const local = href.startsWith("#");
    return <a id={id && scope + id} title={title} href={local ? "#" + scope + href.slice(1) : href}
      aria-label={label} aria-describedby={description && scope + description}
      target={local ? undefined : "_blank"} rel={local ? undefined : "noreferrer noopener"}
      className="underline decoration-border-strong underline-offset-2 hover:decoration-foreground">
      <Linked value={true}>{children}</Linked>
    </a>;
  },
  pre: ({ children }) => (
    <Fenced value={true}>
      <Section asChild tabIndex={0} aria-label="Code" className="block overflow-x-auto rounded-md bg-muted p-md font-mono text-mono leading-mono">
        <pre>{children}</pre>
      </Section>
    </Fenced>
  ),
  // No design-system primitive fits a markdown table: `DataTable` is a sortable,
  // paginated data grid, and this is prose the model wrote. Kept raw, and kept
  // scrollable so a wide table never widens the conversation column.
  table: ({ children }) => (
    <Section className="block overflow-x-auto" aria-label="Table" tabIndex={0}>
      <table className="w-full min-w-min wrap-normal text-conversation text-foreground">{children}</table>
    </Section>
  ),
  th: ({ children, style }) => (
    <th style={style} className="border border-border px-md py-sm text-left font-medium">{children}</th>
  ),
  td: ({ children, style }) => <td style={style} className="border border-border px-md py-sm">{children}</td>,
} satisfies Components;
const STANDALONE_COMPONENTS = {
  ...COMPONENTS,
  pre: ({children}) => <StandaloneFence value>{children}</StandaloneFence>,
  code: function StandaloneCode({children, className, node}) {
    const previewEnd = useContext(MessagePreviewEnd);
    if (!useContext(StandaloneFence)) return <Code>{children}</Code>;
    const block = <COMPONENTS.pre><Code>{children}</Code></COMPONENTS.pre>;
    // A preview can end inside a fence. Only offer copying for blocks known to end before the cut.
    const end = node?.position?.end.offset;
    if (previewEnd === null || (end !== undefined && end < previewEnd)) {
      return <CodeBlockFrame language={className?.slice("language-".length)} code={typeof children === "string" ? children : ""}>
        {block}
      </CodeBlockFrame>;
    }
    return block;
  },
} satisfies Components;
const EXTERNAL_COMPONENTS = {
  ...STANDALONE_COMPONENTS,
  // Incoming app events can render as soon as a conversation opens.
  img: ({alt}) => <span>{alt || "Image"}</span>,
} satisfies Components;

// Match the approved conversation type in setup and saved fleet chat.
const BODY_CLASS = "fleet-markdown min-w-0 space-y-md wrap-anywhere font-sans text-conversation leading-conversation";

const Streaming = createContext(false);

// Markdown owns block identity. Animate only the new suffix of plain prose,
// keeping at most one extra span even if a provider sends one character at a time.
function ReplyParagraph({children}: {children?: ReactNode}) {
  const streaming = useContext(Streaming);
  // A selected text node stays attached when the stream settles.
  const [arrivedLive] = useState(streaming);
  return <p className="leading-conversation">{arrivedLive && typeof children === "string"
    ? <ArrivingText text={children} streaming={streaming} /> : children}</p>;
}

function ArrivingText({text, streaming}: {text: string; streaming: boolean}) {
  const [arrival, setArrival] = useState({length: text.length, from: 0});
  if (arrival.length !== text.length) setArrival({length: text.length, from: streaming && text.length > arrival.length ? arrival.length : 0});
  return <>{text.slice(0, arrival.from)}<span key={arrival.from} className="fleet-text-suffix">{text.slice(arrival.from)}</span></>;
}

const REPLY_COMPONENTS = {
  ...STANDALONE_COMPONENTS,
  p: ReplyParagraph,
  strong: ({children}) => <strong>{children}</strong>,
  img: props => typeof props.src === "string" && workspaceRef(props.src)
    ? <ReplyFile href={props.src}>{props.alt || "Image"}</ReplyFile> : COMPONENTS.img(props),
  a: props => workspaceRef(props.href) && props.href ? <ReplyFile href={props.href}>{props.children}</ReplyFile> : <COMPONENTS.a {...props} />,
} satisfies Components;

function SavedReply({className, children}: StreamdownProps) {
  return <div className={className}>
    <Markdown components={REPLY_COMPONENTS} remarkPlugins={REMARK_PLUGINS} rehypePlugins={REPLY_PLUGINS}>{children}</Markdown>
  </div>;
}

function ReplyText({text, streaming}: {text: string; streaming: boolean}) {
  const previewEnd = useContext(MessagePreviewEnd);
  // Keep the same block nodes when a live reply settles, including any selection.
  const [live, setLive] = useState(streaming);
  if (streaming && !live) setLive(true);
  const className = streaming ? BODY_CLASS + " fleet-arriving-text" : BODY_CLASS;
  const saved = <SavedReply className={className}>{text}</SavedReply>;
  // Streamdown positions are local to each block. A folded preview needs document offsets.
  if (!live || previewEnd !== null) return saved;
  return <Suspense fallback={saved}>
    <Streamdown className={className} mode="streaming" isAnimating={streaming} parseIncompleteMarkdown={streaming}
      components={REPLY_COMPONENTS} remarkPlugins={REMARK_PLUGINS} rehypePlugins={REPLY_PLUGINS}
      urlTransform={defaultUrlTransform}>{text}</Streamdown>
  </Suspense>;
}

export const FleetReplyMarkdown = memo(function FleetReplyMarkdown({text, turnId, running, streaming}: {
  text: string;
  turnId: string;
  running: boolean;
  streaming: boolean;
}) {
  const scope = useId();
  const streams = useOptionalFleetStreams();
  const fleet = useFleetScope();
  // Keep the deferred text and its commit measurement in the same render.
  const deferred = useDeferredValue(text);
  useLayoutEffect(() => {
    if (streaming && fleet) streams?.answerRendered(fleet.fleetId, turnId, deferred.length);
  }, [deferred, streaming, streams, fleet, turnId]);
  return (
    <DocumentId value={scope}>
      <Streaming value={streaming}>
        <MessageExpansion text={text} running={running}>{shown =>
          <ReplyText text={streaming ? deferred : shown} streaming={streaming} />
        }</MessageExpansion>
      </Streaming>
    </DocumentId>
  );
});

export const FleetMarkdown = memo(function FleetMarkdown({ children, expandable = false, preserveBreaks = false, external = false }: {
  children: string; expandable?: boolean; preserveBreaks?: boolean; external?: boolean;
}) {
  const scope = useId();
  const body = (text: string) => (
    <div className={BODY_CLASS}>
      <Markdown components={external ? EXTERNAL_COMPONENTS : STANDALONE_COMPONENTS} remarkPlugins={preserveBreaks ? PRESERVE_BREAKS_PLUGINS : REMARK_PLUGINS}>
        {text}
      </Markdown>
    </div>
  );
  return (
    <DocumentId value={scope}>
      {expandable ? <MessageExpansion text={children}>{body}</MessageExpansion> : body(children)}
    </DocumentId>
  );
});

function Code({ children }: { children: ReactNode }) {
  if (useContext(Fenced)) return <code>{children}</code>;
  return (
    <code className="fleet-inline-code rounded-sm px-xs font-mono">{children}</code>
  );
}
