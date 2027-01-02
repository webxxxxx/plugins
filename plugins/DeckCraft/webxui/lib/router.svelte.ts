import { ENTRY_PAGE } from "./entry-page";

function readRoute(): string {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return raw || ENTRY_PAGE;
}

class Router {
  page = $state(readRoute());

  constructor() {
    if (typeof window !== "undefined") {
      window.addEventListener("hashchange", () => {
        this.page = readRoute();
      });
    }
  }

  navigate(page: string) {
    window.location.hash = `#/${page}`;
  }
}

export const router = new Router();
