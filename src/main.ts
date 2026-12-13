import { mount } from "svelte";
import App from "./App.svelte";
// Geist for the UI and JetBrains Mono for code (both SIL OFL 1.1), bundled:
// the app makes no network requests.
import "@fontsource-variable/geist/wght.css";
import "@fontsource-variable/jetbrains-mono/wght.css";
import "@fontsource-variable/jetbrains-mono/wght-italic.css";
import "./app.css";

export default mount(App, { target: document.getElementById("app")! });
