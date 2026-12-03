/**
 * The rich-text demo: `kit.markdown`, `kit.mermaid` and `kit.image`, with links routed by the
 * model. `app:<page>` links switch pages; web links ask first, then open with `RuneShell.openUrl`.
 * The thread page is 500 Markdown messages in a `virtualList`.
 */
import { Command, UiSchema } from "effect/ui"
import { component, dataUrl, RuneShell } from "@just-be/effect-rune"
import type { LinkEvent } from "@just-be/effect-rune"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"

export const PAGES = ["guide", "diagrams", "images", "thread"] as const
export type Page = typeof PAGES[number]
const TITLES: Record<Page, string> = {
  guide: "Guide",
  diagrams: "Diagrams",
  images: "Images",
  thread: "Thread"
}

/** ASCII `s` as bytes (no `TextEncoder` in the script runtime). */
const ascii = (s: string): Uint8Array => Uint8Array.from(s, c => c.charCodeAt(0) & 0xff)

const LOGO_SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">` +
  `<rect width="120" height="80" rx="12" fill="#1f6feb"/>` +
  `<circle cx="40" cy="40" r="20" fill="#ffffff"/><rect x="66" y="22" width="36" height="36" rx="6" fill="#ffd33d"/></svg>`

/** In-memory bytes: what an app gets from a file picker or an HTTP body. */
export const LOGO_BYTES = ascii(LOGO_SVG)
export const LOGO = dataUrl(LOGO_BYTES, "image/svg+xml")

export const GUIDE = `# Rich text in effect-rune

\`kit.markdown\` renders **CommonMark** with GFM tables, task lists and ~~strikethrough~~. Text is
selectable across blocks (Cmd+A, Cmd+C). See the [diagrams](app:diagrams), the
[images](app:images), or a [500-message thread](app:thread).

Links are events: this app opens [Effect's site](https://effect.website) only after you confirm,
and bare URLs like https://github.com/anomalyco/rune link too.

## Code

Code blocks are highlighted and get a copy button:

\`\`\`ts
const program = Effect.gen(function* () {
  const n = yield* Ref.get(counter)
  return n + 1
})
\`\`\`

\`\`\`rust
fn main() {
    effect_rune_runner::Runner::from_args().run();
}
\`\`\`

## Tables and lists

| Tag | Props | Events |
|---|---|---|
| \`kit.markdown\` | \`source\`, \`size\`, colours | \`link\`, \`copy\`, \`imageError\` |
| \`kit.mermaid\` | \`source\`, \`maxWidth\` | \`error\` |
| \`kit.image\` | \`src\`, \`width\`, \`height\`, \`fit\` | \`load\`, \`error\` |

- [x] Links routed by the model
- [ ] Your feature here

> Diagrams draw inline from a \`mermaid\` fence:

\`\`\`mermaid
flowchart LR
  TS[effect/ui model] -->|commit| Rust[EffectView]
  Rust -->|link event| TS
\`\`\`

An image from bytes: ![The logo](${LOGO})
`

export const DIAGRAMS = {
  flow: `flowchart TD
  Click[Link clicked] --> Event{href}
  Event -->|app:| Navigate[Switch page]
  Event -->|https:| Confirm[Ask, then open]`,
  sequence: `sequenceDiagram
  participant TS as effect/ui
  participant R as Rune
  TS->>R: commit (kit.markdown)
  R-->>TS: link { href, text }`,
  broken: `kanban
  todo
    Write docs`
} as const
export type Diagram = keyof typeof DIAGRAMS

/** Message `i` of the thread. */
export const threadMessage = (i: number): string =>
  `**${i % 3 === 0 ? "Ada" : i % 3 === 1 ? "Grace" : "Linus"}** · message ${i}\n\n` +
  `A reply with \`inline code\` and a [link](app:guide)${i % 5 === 0 ? ", and a list:\n\n- one\n- two" : "."}` +
  (i % 4 === 0 ? `\n\n\`\`\`ts\nconst reply${i} = yield* fetchReply(${i})\n\`\`\`` : "")

export const THREAD_SIZE = 500

export const Message = UiSchema.TaggedEnum({
  Linked: { href: Schema.String, text: Schema.NullOr(Schema.String) },
  Go: { page: Schema.Literals(PAGES) },
  OpenConfirmed: {},
  OpenCancelled: {},
  Opened: { href: Schema.String },
  OpenFailed: { message: Schema.String },
  Copied: { language: Schema.NullOr(Schema.String) },
  PickedDiagram: { diagram: Schema.Literals(["flow", "sequence", "broken"]) },
  DiagramFailed: { kind: Schema.String, message: Schema.String },
  ImageLoaded: { name: Schema.String, width: Schema.Number, height: Schema.Number },
  ImageFailed: { name: Schema.String, message: Schema.String }
})

/** Opens `href` in the browser (the runner's shell service). */
export const OpenLink = Command.make(
  "markdown/OpenLink",
  { args: { href: Schema.String } },
  ({ href }) =>
    RuneShell.openUrl(href).pipe(
      Effect.as(Message.Opened({ href })),
      Effect.catch(e => Effect.succeed(Message.OpenFailed({ message: String(e) })))
    )
)

const Model = Schema.Struct({
  page: Schema.Literals(PAGES),
  /** A web link waiting for the person to confirm. */
  pending: Schema.NullOr(Schema.Struct({ href: Schema.String, text: Schema.NullOr(Schema.String) })),
  status: Schema.String,
  diagram: Schema.Literals(["flow", "sequence", "broken"]),
  diagramError: Schema.String,
  images: Schema.Array(Schema.String)
})

const isPage = (s: string): s is Page => (PAGES as ReadonlyArray<string>).includes(s)

/** The message a link sends: `app:` links route here, the rest wait for a confirm. */
const linked = (e: LinkEvent) => Message.Linked({ href: e.href, text: e.text ?? null })

export const Rich = component({
  name: "Rich",
  model: Model,
  message: Message
}).make({
  init: () => ({ page: "guide", pending: null, status: "", diagram: "flow", diagramError: "", images: [] }),
  update: {
    Linked: ({ model }, { href, text }) => {
      if (href.startsWith("app:")) {
        const page = href.slice(4)
        return isPage(page)
          ? { ...model, page, pending: null, status: `Went to ${TITLES[page]}` }
          : { ...model, status: `No page ${page}` }
      }
      return { ...model, pending: { href, text } }
    },
    Go: ({ model }, { page }) => ({ ...model, page, pending: null }),
    OpenConfirmed: $ =>
      $.model.pending === null
        ? $.model
        : $.evolve({ pending: null }).run(OpenLink.make({ href: $.model.pending.href })),
    OpenCancelled: ({ model }) => ({ ...model, pending: null }),
    Opened: ({ model }, { href }) => ({ ...model, status: `Opened ${href}` }),
    OpenFailed: ({ model }, { message }) => ({ ...model, status: `Could not open: ${message}` }),
    Copied: ({ model }, { language }) => ({ ...model, status: `Copied ${language ?? "code"}` }),
    PickedDiagram: ({ model }, { diagram }) => ({ ...model, diagram, diagramError: "" }),
    DiagramFailed: ({ model }, { kind, message }) => ({ ...model, diagramError: `${kind}: ${message}` }),
    ImageLoaded: ({ model }, { height, name, width }) => ({
      ...model,
      images: [...model.images, `${name} loaded (${width}×${height})`]
    }),
    ImageFailed: ({ model }, { message, name }) => ({
      ...model,
      images: [...model.images, `${name} failed: ${message}`]
    })
  },
  view: (h, model) => {
    const markdown = (key: string, source: string) =>
      h.kit.markdown.key(key).prop("source", source).style({ w: "full" })
        .on("link", linked)
        .on("copy", e => Message.Copied({ language: e.language ?? null }))
    const page = (() => {
      switch (model.page) {
        case "guide":
          return h.col.key("page-guide").style({ w: "full", grow: 1, scroll: "y", px: 24, py: 16 }).children(
            markdown("guide", GUIDE).prop("proseWidth", 680)
          )
        case "diagrams":
          return h.col.key("page-diagrams").style({ w: "full", grow: 1, scroll: "y", pad: 24, gap: 16 }).children(
            h.row.style({ gap: 8 }).children(
              ...(["flow", "sequence", "broken"] as const).map(d =>
                h.kit.button.key(`diagram-${d}`).prop("label", d).prop("variant", model.diagram === d ? "submit" : "ghost")
                  .on("press", Message.PickedDiagram({ diagram: d }))
              )
            ),
            h.kit.mermaid.key("diagram").prop("source", DIAGRAMS[model.diagram]).prop("maxWidth", 640)
              .on("error", e => Message.DiagramFailed({ kind: e.kind, message: e.message })),
            model.diagramError === ""
              ? null
              : h.text.key("diagram-error").style({ color: "danger", font: "small" }).children(model.diagramError)
          )
        case "images":
          return h.col.key("page-images").style({ w: "full", grow: 1, scroll: "y", pad: 24, gap: 16 }).children(
            h.row.style({ gap: 16, wrap: true }).children(
              h.kit.image.key("img-bytes").bytes(LOGO_BYTES, "image/svg+xml").prop("alt", "Logo from bytes")
                .prop("width", 120)
                .on("load", e => Message.ImageLoaded({ name: "bytes", width: e.width, height: e.height })),
              h.kit.image.key("img-cover").prop("src", LOGO).prop("width", 80).prop("height", 80).prop("fit", "cover")
                .prop("alt", "Cover"),
              h.kit.image.key("img-contain").prop("src", LOGO).prop("width", 80).prop("height", 80)
                .prop("fit", "contain").prop("alt", "Contain"),
              h.kit.image.key("img-remote").prop("src", "https://github.com/anomalyco.png?size=160")
                .prop("width", 80).prop("height", 80).prop("fit", "cover").prop("alt", "A remote avatar")
                .on("load", e => Message.ImageLoaded({ name: "remote", width: e.width, height: e.height }))
                .on("error", e => Message.ImageFailed({ name: "remote", message: e.message })),
              h.kit.image.key("img-missing").prop("src", "missing/picture.png").prop("width", 160).prop("height", 80)
                .prop("alt", "A missing picture")
                .on("error", e => Message.ImageFailed({ name: "missing", message: e.message }))
            ),
            h.col.key("image-log").style({ gap: 4 }).children(
              ...model.images.map((line, i) =>
                h.text.key(`image-log-${i}`).style({ font: "small", color: "muted" }).children(line)
              )
            )
          )
        case "thread":
          return h.virtualList.key("thread").rowHeight(96).style({ w: "full", grow: 1 }).children(
            ...Array.from({ length: THREAD_SIZE }, (_, i) =>
              h.col.key(`msg-${i}`).style({ w: "full", px: 24, py: 8 }).children(
                h.kit.markdown.key(`msg-md-${i}`).prop("source", threadMessage(i)).prop("size", "small")
                  .prop("copyButton", false).on("link", linked)
              )
            )
          )
      }
    })()
    return h.row.style({ w: "full", h: "full", fill: "bg" }).children(
      h.col.style({ w: 180, h: "full", pad: 12, pt: 36, gap: 4, fill: "card" }).children(
        ...PAGES.map(p =>
          h.kit.button.key(`nav-${p}`).prop("label", TITLES[p]).prop("variant", model.page === p ? "submit" : "ghost")
            .on("press", Message.Go({ page: p }))
        )
      ),
      h.col.style({ grow: 1, h: "full", pt: 28 }).children(
        model.pending === null
          ? null
          : h.row.key("confirm").style({ w: "full", px: 24, py: 8, gap: 12, align: "center", fill: "card" }).children(
            h.text.key("confirm-text").style({ grow: 1, shrink: true, truncate: true }).children(
              `Open ${model.pending.text === null ? "" : `“${model.pending.text}” `}${model.pending.href}?`
            ),
            h.kit.button.key("confirm-open").prop("label", "Open").prop("variant", "submit")
              .on("press", Message.OpenConfirmed()),
            h.kit.button.key("confirm-cancel").prop("label", "Cancel").prop("variant", "ghost")
              .on("press", Message.OpenCancelled())
          ),
        page,
        h.text.key("status").style({ px: 24, py: 6, font: "small", color: "muted" }).children(model.status)
      )
    )
  }
})
