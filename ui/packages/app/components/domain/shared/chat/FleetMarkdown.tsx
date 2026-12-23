"use client";

import { createContext, memo, useContext, useState, type ReactNode } from "react";
import { MarkdownTextPrimitive, memoizeMarkdownComponents } from "@assistant-ui/react-markdown";
import { useAuiState } from "@assistant-ui/react";
import Markdown, { type Components } from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { MessageExpansion } from "./MessageExpansion";
import { ReplyFile } from "./ReplyFiles";
import { CodeBlock } from "@/components/assistant-ui/CodeBlock";

/**
 * A fleet's reply, as markdown.
 *
 * Assistant messages use the library's streaming text-part renderer. Standalone
 * text, including user messages, uses the same markdown engine and elements.
 * Raw HTML is never parsed: models and users are untrusted authors.
 *
 * Every element maps to a design-system token rather than to prose defaults, so
 * a reply sits in the same type scale as the surface around it.
 */

/** Set by `pre`, so a fenced block's `code` does not also render as a chip. */
const Fenced = createContext(false);

// Module scope, so a finished block's props never change identity under it.
const REMARK_PLUGINS = [remarkGfm];
const PRESERVE_BREAKS_PLUGINS = [remarkGfm, remarkBreaks];

// Workspace paths are guest references. Never navigate to them on the dashboard origin.
function workspaceRef(path: string | undefined) {
  return !!path && /^\/workspace(?:[/?#]|$|%2f)/i.test(path);
}

// Replace guest image nodes after resolving reference-style Markdown. Leave ordinary
// images to the renderer, including its URL safety checks and alt text handling.
type MarkdownNode = {type: string; tagName?: string; properties?: Record<string, unknown>; children?: MarkdownNode[]; value?: string};
function inertWorkspaceImages() {
  function visit(node: MarkdownNode) {
    const src = node.properties?.src;
    if (node.tagName === "img" && typeof src === "string" && workspaceRef(src)) {
      node.tagName = "a";
      const alt = node.properties?.alt;
      node.children = [{type: "text", value: typeof alt === "string" && alt ? alt : "Image"}];
      node.properties = {href: src};
    }
    node.children?.forEach(visit);
  }
  return visit;
}
const HTML_PLUGINS = [inertWorkspaceImages];

const COMPONENTS = {
  p: ({ children }) => <p className="leading-conversation">{children}</p>,
  ul: ({ children, className }) => {
    const isTaskList = className?.split(/\s+/).includes("contains-task-list") ?? false;
    return (
      <ul className={isTaskList ? "contains-task-list list-none space-y-md ps-0" : "list-disc space-y-md ps-[1.4em]"}>
        {children}
      </ul>
    );
  },
  ol: ({ children, start }) => <ol start={start} className="list-decimal space-y-md ps-[1.4em]">{children}</ol>,
  li: ({ children, className }) => {
    const isTaskItem = className?.split(/\s+/).includes("task-list-item") ?? false;
    return (
      <li className={isTaskItem ? "task-list-item list-none space-y-xs leading-conversation" : "space-y-xs leading-conversation"}>
        {children}
      </li>
    );
  },
  input: ({ type, checked, disabled }) => (
    <input
      type={type}
      checked={checked}
      disabled={disabled}
      className="fleet-markdown-checkbox mr-sm align-middle"
    />
  ),
  strong: ({ children }) => <strong className="font-bold text-foreground">{children}</strong>,
  em: ({ children }) => <em className="italic">{children}</em>,
  h1: ({ children }) => <Heading>{children}</Heading>,
  h2: ({ children }) => <Heading>{children}</Heading>,
  h3: ({ children }) => <Heading>{children}</Heading>,
  h4: ({ children }) => <Heading>{children}</Heading>,
  h5: ({ children }) => <Heading>{children}</Heading>,
  h6: ({ children }) => <Heading>{children}</Heading>,
  blockquote: ({ children }) => (
    <blockquote className="border-l-2 border-border pl-md text-muted-foreground">
      {children}
    </blockquote>
  ),
  hr: () => <hr className="border-border" />,
  // A model is an untrusted author: every link it writes opens away from the
  // dashboard and cannot reach back through `window.opener`.
  a: ({ children, href }) => workspaceRef(href) ? <span>{children}</span> : (
    <a
      href={href}
      target="_blank"
      rel="noreferrer noopener"
      className="underline decoration-border-strong underline-offset-2 hover:decoration-foreground"
    >
      {children}
    </a>
  ),
  pre: ({ children }) => (
    <Fenced value={true}>
      <pre className="overflow-x-auto rounded-md bg-muted p-md font-mono text-mono leading-mono">
        {children}
      </pre>
    </Fenced>
  ),
  code: ({ children }) => <Code>{children}</Code>,
  // No design-system primitive fits a markdown table: `DataTable` is a sortable,
  // paginated data grid, and this is prose the model wrote. Kept raw, and kept
  // scrollable so a wide table never widens the conversation column.
  table: ({ children }) => (
    <div className="overflow-x-auto">
      <table className="w-full text-conversation">{children}</table>
    </div>
  ),
  th: ({ children }) => (
    <th className="border border-border px-sm py-xs text-left font-medium">{children}</th>
  ),
  td: ({ children }) => <td className="border border-border px-sm py-xs">{children}</td>,
} satisfies Components;
const EXTERNAL_COMPONENTS = {
  ...COMPONENTS,
  // Incoming integrations can render as soon as a conversation opens.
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

const REPLY_COMPONENTS = memoizeMarkdownComponents({...COMPONENTS,
  a: props => workspaceRef(props.href) && props.href ? <ReplyFile href={props.href}>{props.children}</ReplyFile> : COMPONENTS.a(props),
  p: ReplyParagraph, CodeHeader: () => null, SyntaxHighlighter: CodeBlock});

/** Keep the library's text-part renderer mounted through streaming and completion. */
export const FleetReplyMarkdown = memo(function FleetReplyMarkdown({streaming}: {streaming: boolean}) {
  const length = useAuiState(state => state.message.content.reduce((total, part) => total + (part.type === "text" ? part.text.length : 0), 0));
  const running = useAuiState(state => state.message.status?.type === "running");
  return <Streaming value={streaming}><MessageExpansion length={length} running={running}>{display => <MarkdownTextPrimitive className={streaming ? BODY_CLASS + " fleet-arriving-text" : BODY_CLASS} components={REPLY_COMPONENTS}
    rehypePlugins={HTML_PLUGINS} remarkPlugins={REMARK_PLUGINS} preprocess={display} smooth={false} defer />}</MessageExpansion></Streaming>;
});

export const FleetMarkdown = memo(function FleetMarkdown({ children, expandable = false, preserveBreaks = false, external = false }: {
  children: string; expandable?: boolean; preserveBreaks?: boolean; external?: boolean;
}) {
  return (
    <MessageExpansion length={expandable ? children.length : 0}>{display =>
    <div className={BODY_CLASS}>
      <Markdown components={external ? EXTERNAL_COMPONENTS : COMPONENTS} rehypePlugins={HTML_PLUGINS} remarkPlugins={preserveBreaks ? PRESERVE_BREAKS_PLUGINS : REMARK_PLUGINS}>
        {display(children)}
      </Markdown>
    </div>
    }</MessageExpansion>
  );
});

// One compact heading scale keeps answers scannable within the conversation.
function Heading({ children }: { children: ReactNode }) {
  return <h2 className="mb-md text-conversation-heading font-title leading-conversation-heading text-foreground">{children}</h2>;
}

function Code({ children }: { children: ReactNode }) {
  if (useContext(Fenced)) return <code>{children}</code>;
  return (
    <code className="fleet-inline-code rounded-sm px-xs font-mono">{children}</code>
  );
}
