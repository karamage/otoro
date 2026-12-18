import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource/ibm-plex-sans-jp/400.css";
import "@fontsource/ibm-plex-sans-jp/600.css";
import "@fontsource-variable/jetbrains-mono";
import "@xyflow/react/dist/style.css";
import "./styles.css";
import { App } from "./App";
import { LocaleContext, initialLocale, type Locale } from "./i18n";
import { WorkbenchProvider } from "./store";
import { ToastProvider } from "./components/common";

function Root() {
  const [locale, setLocaleState] = useState<Locale>(initialLocale);
  const setLocale = (l: Locale) => {
    localStorage.setItem("otoro.locale", l);
    document.documentElement.lang = l;
    setLocaleState(l);
  };
  document.documentElement.lang = locale;
  return (
    <LocaleContext.Provider value={{ locale, setLocale }}>
      <ToastProvider>
        <WorkbenchProvider>
          <App />
        </WorkbenchProvider>
      </ToastProvider>
    </LocaleContext.Provider>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
