import { mount } from "svelte";
import App from "./App.svelte";
// JetBrains Mono (SIL OFL 1.1), bundled: the app makes no network requests.
import "@fontsource-variable/jetbrains-mono/wght.css";
import "@fontsource-variable/jetbrains-mono/wght-italic.css";
import "./app.css";

export default mount(App, { target: document.getElementById("app")! });
