// The entry `effect-rune run` bundles.
import { RuneApp } from "@just-be/effect-rune"
import { TodoApp } from "./app.ts"

RuneApp.run(TodoApp, {})
