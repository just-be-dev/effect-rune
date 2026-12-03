/**
 * The M3 feed demo: stories fetched from the app's Rust through async host functions
 * (`fetchStories`, `fetchLatest`), shown in a `virtualList` whose rows slide in, fade out and
 * spring into place; a Kit list of topics with a search field; a loading dot whose opacity is a
 * `Live` value driven from a Stream (no commits); and a live feed that prepends new stories as the
 * Rust side publishes them (`latestStories`, a host stream: no polling).
 */
import { Command, Subscription, UiSchema } from "effect/ui"
import { component, RuneHostFn, RuneLive } from "@just-be/effect-rune"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import * as Stream from "effect/Stream"

export const TOPICS = ["All", "Rust", "Effect", "UI", "Graphics", "Compilers", "Databases", "Networking"] as const

export const Story = Schema.Struct({
  id: Schema.Number,
  title: Schema.String,
  topic: Schema.String,
  by: Schema.String,
  score: Schema.Number
})
export type Story = typeof Story.Type

const Query = Schema.Struct({ topic: Schema.NullOr(Schema.String), page: Schema.Number })

/** A page of stories (20), newest first; `topic: null` for all. Rust: `feed::host`. */
export const fetchStories = RuneHostFn.make("fetchStories", { args: Query, success: Schema.Array(Story) })

/** Why the live feed stopped. */
export const FeedError = Schema.TaggedStruct("Offline", { message: Schema.String })

/**
 * New stories after `after` as Rust publishes them: a host stream (`add_stream_blocking`). The
 * subscription that reads it closes it when Live is switched off, which stops the Rust side.
 */
export const latestStories = RuneHostFn.stream("latestStories", {
  args: Schema.Struct({ after: Schema.Number, topic: Schema.NullOr(Schema.String) }),
  item: Story,
  error: FeedError
})

export const Message = UiSchema.TaggedEnum({
  Loaded: { topic: Schema.Number, page: Schema.Number, stories: Schema.Array(Story) },
  Failed: { message: Schema.String },
  LoadMore: {},
  Retry: {},
  PickedTopic: { index: Schema.Number },
  SearchedTopics: { text: Schema.String },
  Dismissed: { id: Schema.Number },
  Voted: { id: Schema.Number },
  ToggledLive: { on: Schema.Boolean },
  Arrived: { topic: Schema.Number, story: Story }
})

const topicArg = (index: number) => (index === 0 ? null : TOPICS[index] ?? null)

export const Load = Command.make(
  "feed/Load",
  { args: { topic: Schema.Number, page: Schema.Number } },
  ({ page, topic }) =>
    fetchStories({ topic: topicArg(topic), page }).pipe(
      Effect.map(stories => Message.Loaded({ topic, page, stories })),
      Effect.catch(e => Effect.succeed(Message.Failed({ message: e.message })))
    )
)

/** The live feed for `topic`: each story as a message, and a failure as `Failed`. */
const live = (topic: number, after: number) =>
  latestStories({ after, topic: topicArg(topic) }).pipe(
    Stream.map(story => Message.Arrived({ topic, story })),
    Stream.catch(e => Stream.succeed(Message.Failed({ message: e.message })))
  )

const Model = Schema.Struct({
  stories: Schema.Array(Story),
  topic: Schema.Number,
  topicQuery: Schema.String,
  page: Schema.Number,
  loading: Schema.Boolean,
  error: Schema.String,
  live: Schema.Boolean
})
type Model = typeof Model.Type

/** The loading dot's opacity: a slow breathing between 0.25 and 1, about 30 values a second. */
const pulse = Stream.tick("33 millis").pipe(
  Stream.zipWithIndex,
  Stream.map(([, i]) => 0.25 + 0.75 * (0.5 + 0.5 * Math.cos(i * 0.2)))
)

const newest = (m: Model) => m.stories.reduce((n, s) => Math.max(n, s.id), 0)

export const Feed = component({
  name: "Feed",
  model: Model,
  message: Message
}).make({
  init: $ =>
    $.set({ stories: [], topic: 0, topicQuery: "", page: 0, loading: true, error: "", live: false })
      .run(Load.make({ topic: 0, page: 0 })),
  update: {
    Loaded: ($, { page, stories, topic }) => {
      // A page for a topic no longer shown arrived late.
      if (topic !== $.model.topic) return $.model
      const known = new Set($.model.stories.map(s => s.id))
      return $.evolve({
        stories: [...(page === 0 ? [] : $.model.stories), ...stories.filter(s => page === 0 || !known.has(s.id))],
        page,
        loading: false,
        error: ""
      }).viewTransition(page === 0 ? ["instant"] : [])
    },
    Failed: ({ model }, { message }) => ({ ...model, loading: false, error: message }),
    LoadMore: $ =>
      $.model.loading
        ? $.model
        : $.evolve({ loading: true }).run(Load.make({ topic: $.model.topic, page: $.model.page + 1 })),
    Retry: $ => $.evolve({ loading: true, error: "" }).run(Load.make({ topic: $.model.topic, page: 0 })),
    PickedTopic: ($, { index }) =>
      index === $.model.topic
        ? $.model
        : $.evolve({ topic: index, stories: [], page: 0, loading: true, error: "" })
          .run(Load.make({ topic: index, page: 0 })),
    SearchedTopics: ({ model }, { text }) => ({ ...model, topicQuery: text }),
    Dismissed: ($, { id }) => $.evolve({ stories: $.model.stories.filter(s => s.id !== id) }).viewTransition(),
    Voted: ({ model }, { id }) => ({
      ...model,
      stories: model.stories.map(s => (s.id === id ? { ...s, score: s.score + 1 } : s))
    }),
    ToggledLive: ({ model }, { on }) => ({ ...model, live: on }),
    Arrived: ($, { story, topic }) =>
      topic !== $.model.topic || $.model.stories.some(s => s.id === story.id)
        ? $.model
        : $.evolve({ stories: [story, ...$.model.stories] }).viewTransition(["spring:0.45:0.15"])
  },
  subscriptions: ({ model }) => [
    model.loading && RuneLive.drive("pulse", "pulse", pulse),
    // Keyed by topic: picking another topic closes this stream and opens the next.
    model.live && Subscription.make(`live-${model.topic}`, live(model.topic, newest(model)))
  ],
  view: (h, model) => {
    const q = model.topicQuery.trim().toLowerCase()
    const topics = TOPICS.map((label, index) => ({ label, index })).filter(t => t.label.toLowerCase().includes(q))
    const row = (s: Story) =>
      h.row
        .key(`story-${s.id}`)
        .style({ w: "full", gap: 12, px: 16, py: 10, align: "center", enter: "slide-down", exit: "fade", layout: true })
        .children(
          h.kit.button.key(`vote-${s.id}`).style({ w: 72 }).prop("label", `▲ ${s.score}`).prop("variant", "ghost")
            .on("press", Message.Voted({ id: s.id })),
          h.col.style({ grow: 1, gap: 2, shrink: true }).children(
            h.text.key(`title-${s.id}`).style({ font: "bodyMedium", truncate: true }).children(s.title),
            h.text.style({ font: "small", color: "muted" }).children(`${s.topic} · ${s.by}`)
          ),
          h.kit.button.key(`dismiss-${s.id}`).prop("label", "Hide").prop("variant", "ghost")
            .on("press", Message.Dismissed({ id: s.id }))
        )
    return h.row.style({ w: "full", h: "full", fill: "bg" }).children(
      // pt clears the window buttons over the content (Rune windows have a transparent titlebar).
      h.col.style({ w: 220, h: "full", pad: 12, pt: 36, gap: 8, fill: "card" }).children(
        h.text.style({ font: "smallMedium", color: "muted" }).children("Topics"),
        h.kit.list
          .key("topics")
          .prop("items", topics.map(t => ({ label: t.label, selected: t.index === model.topic })))
          .prop("value", model.topicQuery)
          .prop("searchPlaceholder", "Filter topics")
          .prop("emptyMessage", "No topics")
          .on("select", i => Message.PickedTopic({ index: topics[i]?.index ?? model.topic }))
          .on("change", text => Message.SearchedTopics({ text }))
      ),
      h.col.style({ grow: 1, h: "full" }).children(
        h.row.style({ w: "full", px: 16, py: 12, gap: 12, align: "center" }).children(
          h.text.key("heading").style({ font: "bodyMedium", size: 18 }).children(TOPICS[model.topic] ?? "All"),
          model.loading
            ? h.box.key("loading").style({ w: 10, h: 10, radius: "full", fill: "accent" }).live("opacity", "pulse")
            : null,
          h.text.key("count").style({ font: "small", color: "muted" }).children(
            model.loading && model.stories.length === 0 ? "Loading…" : `${model.stories.length} stories`
          ),
          h.spacer,
          h.kit.toggle.key("live").prop("checked", model.live).prop("label", "Live")
            .on("change", on => Message.ToggledLive({ on })),
          h.kit.button.key("more").prop("label", model.loading ? "Loading…" : "Load more")
            .prop("disabled", model.loading).on("press", Message.LoadMore())
        ),
        model.error === ""
          ? null
          : h.row.key("error").style({ px: 16, py: 8, gap: 12, align: "center", enter: "fade", exit: "fade" })
            .children(
              h.text.style({ color: "danger" }).children(model.error),
              h.kit.button.key("retry").prop("label", "Retry").on("press", Message.Retry())
            ),
        h.virtualList.key("stories").rowHeight(56).style({ grow: 1 }).children(...model.stories.map(row))
      )
    )
  }
})
