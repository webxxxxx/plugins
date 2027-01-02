import { mount } from "svelte";
import App from "./lib/App.svelte";
import "./app.css";

mount(App, { target: document.getElementById("app")! });
