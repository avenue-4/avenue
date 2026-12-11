import { render } from "preact";

import App from "./App";
import { ErrorBoundary, RenderFailed } from "./components/ErrorBoundary";
import { ToastProvider } from "./components/ui";
import { I18nProvider } from "./i18n";
import "./index.css";

render(
  <I18nProvider>
    <ToastProvider>
      <ErrorBoundary fallback={(error, retry) => <RenderFailed error={error} retry={retry} />}>
        <App />
      </ErrorBoundary>
    </ToastProvider>
  </I18nProvider>,
  document.getElementById("root")!,
);
