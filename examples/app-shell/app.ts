/**
 * The Kit breadth demo: an app shell built only from the Kit vocabulary, with no Rust
 * registrations.
 *
 * - `h.kit.splitView`: a sidebar, a main pane and an inspector. Rune owns the widths while the
 *   user drags or collapses a pane and sends `resize` once it settles; the Model keeps the
 *   numbers (a real app would save them) and passes them back as props.
 * - `h.kit.listRow` in a `virtualList`: icon, title, second line, time, badge and status.
 * - `h.kit.tabs` in the main pane, `h.kit.checkbox` in the inspector.
 * - `h.kit.sheet`: the settings sheet, open while `settingsOpen`. Escape, its close button and a
 *   press outside send `close`. It holds a `segmented`, a `select` and a secure `textField`.
 */
import { UiSchema } from "effect/ui"
import { component } from "@just-be/effect-rune"
import type { BadgeTone, IconName, PaneChange, RowStatus } from "@just-be/effect-rune"
import * as Schema from "effect/Schema"

const Theme = Schema.Literals(["system", "light", "dark"])
const Tab = Schema.Literals(["overview", "activity"])
const Pane = Schema.Struct({ width: Schema.Number, open: Schema.Boolean })

export const Thread = Schema.Struct({
  id: Schema.Number,
  title: Schema.String,
  project: Schema.String,
  time: Schema.String,
  unread: Schema.Number,
  status: Schema.optional(Schema.Literals(["busy", "attention", "unread"])),
  starred: Schema.Boolean
})
export type Thread = typeof Thread.Type

const Model = Schema.Struct({
  threads: Schema.Array(Thread),
  selected: Schema.Number,
  tab: Tab,
  sidebar: Pane,
  inspector: Pane,
  settingsOpen: Schema.Boolean,
  theme: Theme,
  language: Schema.String,
  token: Schema.String
})
type Model = typeof Model.Type

export const Message = UiSchema.TaggedEnum({
  Selected: { id: Schema.Number },
  TabPicked: { tab: Tab },
  Starred: { id: Schema.Number, on: Schema.Boolean },
  Resized: { pane: Schema.Literals(["sidebar", "inspector"]), width: Schema.Number, open: Schema.Boolean },
  SettingsOpened: {},
  SettingsClosed: {},
  ThemePicked: { theme: Theme },
  LanguagePicked: { language: Schema.String },
  TokenTyped: { token: Schema.String }
})

export const languages = [
  { value: "en", label: "English" },
  { value: "fr", label: "Français" },
  { value: "de", label: "Deutsch" }
] as const

const projects = ["effect-rune", "helm", "rune"]
const initialThreads: ReadonlyArray<Thread> = Array.from({ length: 400 }, (_, i) => ({
  id: i,
  title: `Thread ${i + 1}`,
  project: projects[i % projects.length]!,
  time: `${(i % 59) + 1}m`,
  unread: i % 4 === 0 ? (i % 9) + 1 : 0,
  ...(i % 7 === 1 ? { status: "busy" as const } : i % 11 === 2 ? { status: "attention" as const } : {}),
  starred: i % 13 === 0
}))

const statusOf = (t: Thread): RowStatus | undefined => t.status
const toneOf = (t: Thread): BadgeTone => (t.status === "attention" ? "accent" : "neutral")
const iconOf = (t: Thread): IconName => (t.starred ? "starFilled" : "file")

export const AppShell = component({
  name: "AppShell",
  model: Model,
  message: Message
}).make({
  init: () => ({
    threads: initialThreads,
    selected: 0,
    tab: "overview" as const,
    sidebar: { width: 280, open: true },
    inspector: { width: 260, open: true },
    settingsOpen: false,
    theme: "system" as const,
    language: "en",
    token: ""
  }),
  update: {
    Selected: ({ model }, { id }) => ({ ...model, selected: id }),
    TabPicked: ({ model }, { tab }) => ({ ...model, tab }),
    Starred: ({ model }, { id, on }) => ({
      ...model,
      threads: model.threads.map(t => (t.id === id ? { ...t, starred: on } : t))
    }),
    Resized: ({ model }, { pane, width, open }) => ({ ...model, [pane]: { width, open } }),
    SettingsOpened: ({ model }) => ({ ...model, settingsOpen: true }),
    SettingsClosed: ({ model }) => ({ ...model, settingsOpen: false }),
    ThemePicked: ({ model }, { theme }) => ({ ...model, theme }),
    LanguagePicked: ({ model }, { language }) => ({ ...model, language }),
    TokenTyped: ({ model }, { token }) => ({ ...model, token })
  },
  view: (h, model) => {
    const current = model.threads.find(t => t.id === model.selected) ?? model.threads[0]!
    const resized = (c: PaneChange) => Message.Resized({ pane: c.pane, width: c.width, open: c.open })

    const sidebar = h.virtualList.key("threads").rowHeight(45).style({ w: "full", h: "full", pad: 8 }).children(
      ...model.threads.map(t =>
        h.kit.listRow
          .key(`thread-${t.id}`)
          .prop("label", t.title)
          .prop("subtitle", t.project)
          .prop("detail", t.time)
          .prop("icon", iconOf(t))
          .prop("badge", t.unread > 0 ? String(t.unread) : undefined)
          .prop("badgeTone", toneOf(t))
          .prop("status", statusOf(t))
          .prop("selected", t.id === model.selected)
          .on("select", Message.Selected({ id: t.id }))
      )
    )

    const main = h.col.style({ w: "full", h: "full", pad: 24, gap: 16 }).children(
      h.row.style({ align: "center", gap: 12 }).children(
        h.text.style({ font: "bodyMedium", size: 20 }).children(current.title),
        h.spacer,
        h.kit.button.key("settings").prop("label", "Settings").on("press", Message.SettingsOpened())
      ),
      h.kit.tabs
        .key("tabs")
        .prop("value", model.tab)
        .prop("fit", true)
        .prop("options", [
          { value: "overview", label: "Overview" },
          { value: "activity", label: "Activity", badge: String(current.unread) }
        ])
        .on("change", tab => Message.TabPicked({ tab: tab === "activity" ? "activity" : "overview" })),
      model.tab === "overview"
        ? h.text.key("overview").children(`${current.title} belongs to ${current.project}.`)
        : h.text.key("activity").children(`${current.unread} unread, last seen ${current.time} ago.`)
    )

    const inspector = h.col.style({ w: "full", pad: 16, gap: 12 }).children(
      h.text.style({ font: "bodyMedium" }).children("Details"),
      h.kit.checkbox
        .key("starred")
        .prop("checked", current.starred)
        .prop("label", "Starred")
        .prop("description", "Pins it to the top of your list")
        .on("change", on => Message.Starred({ id: current.id, on })),
      h.text.style({ font: "small", color: "muted" }).children(`Project: ${current.project}`),
      h.text.key("layout").style({ font: "small", color: "muted" }).children(
        `Sidebar ${Math.round(model.sidebar.width)} pt${model.sidebar.open ? "" : " (hidden)"}`
      )
    )

    const settings = h.kit.sheet
      .key("settings-sheet")
      .prop("open", model.settingsOpen)
      .prop("title", "Settings")
      .prop("description", "Appearance and your API token.")
      .on("close", Message.SettingsClosed())
      .children(
        h.kit.segmented
          .key("theme")
          .prop("label", "Theme")
          .prop("value", model.theme)
          .prop("options", [
            { value: "system", label: "System" },
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" }
          ])
          .on("change", theme =>
            Message.ThemePicked({ theme: theme === "light" || theme === "dark" ? theme : "system" })),
        h.kit.select
          .key("language")
          .prop("label", "Language")
          .prop("appearance", "field")
          .prop("fill", true)
          .prop("value", model.language)
          .prop("options", languages.map(l => ({ ...l })))
          .on("change", language => Message.LanguagePicked({ language })),
        h.kit.textField
          .key("token")
          .prop("label", "API token")
          .prop("secure", true)
          .prop("value", model.token)
          .on("change", token => Message.TokenTyped({ token })),
        h.kit.button.key("done").prop("label", "Done").prop("variant", "submit").on("press", Message.SettingsClosed())
      )

    return h.col.style({ w: "full", h: "full", fill: "bg" }).children(
      h.kit.splitView
        .key("shell")
        .style({ w: "full", h: "full" })
        .prop("title", "Threads")
        .prop("sidebar", { ...model.sidebar, min: 200, max: 400, bare: true })
        .prop("inspector", { ...model.inspector, min: 200, max: 400 })
        .on("resize", resized)
        .children(sidebar, main, inspector),
      settings
    )
  }
})
