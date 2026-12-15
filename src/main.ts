import { mount } from "svelte";
import App from "./App.svelte";
// Geist for the UI and JetBrains Mono for code (both SIL OFL 1.1), bundled:
// the app makes no network requests.
import "@fontsource-variable/geist/wght.css";
import "@fontsource-variable/jetbrains-mono/wght.css";
import "@fontsource-variable/jetbrains-mono/wght-italic.css";
import "./app.css";
import { mark, perfOn } from "./lib/perf";
import { appearance, cachedTheme } from "./lib/theme.svelte";

mark("js_start");
// Perf runs only (ORANGERY_PERF): the scenario that measures the real app.
if (perfOn) import("./lib/perf-run");

// The last theme, until settings load: no flash of system colours.
appearance.set(cachedTheme());

export default mount(App, { target: document.getElementById("app")! });
mark("mounted");
