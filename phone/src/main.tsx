import { render } from "preact";
import { App, browserDeps } from "./state/app";
import { appStore, StoreContext } from "./ui/hooks";
import { Root } from "./ui/Root";
import "./ui/styles.css";

const app = new App(browserDeps());
void app.init();

render(
  <StoreContext.Provider value={appStore(app)}>
    <Root />
  </StoreContext.Provider>,
  document.getElementById("root") as HTMLElement,
);

if ("serviceWorker" in navigator && location.protocol !== "file:") {
  navigator.serviceWorker.register("./sw.js").catch(() => {});
}
