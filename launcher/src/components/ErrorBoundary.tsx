// Keeps one failing part of the window from taking the whole launcher down: an error thrown while rendering the
// children is caught and the fallback is shown in their place, with the error, until `resetKey` changes or the
// fallback's retry is used.

import { Component, type ComponentChildren } from "preact";

import { errText } from "../api";
import { useT } from "../i18n";
import { Button } from "./ui";

interface Props {
  children?: ComponentChildren;
  /** What is shown in place of the children after they threw; `retry` renders them again. */
  fallback: (error: unknown, retry: () => void) => ComponentChildren;
  /** A new value (the page opened) renders the children again. */
  resetKey?: unknown;
}

interface State {
  failed: boolean;
  error: unknown;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { failed: false, error: undefined };

  static getDerivedStateFromError(error: unknown): State {
    return { failed: true, error };
  }

  componentDidCatch(error: unknown) {
    console.error(error);
  }

  componentDidUpdate(prev: Props) {
    if (this.state.failed && prev.resetKey !== this.props.resetKey) this.setState({ failed: false, error: undefined });
  }

  retry = () => this.setState({ failed: false, error: undefined });

  render() {
    return this.state.failed ? this.props.fallback(this.state.error, this.retry) : this.props.children;
  }
}

/** The fallback of a page or of the window: what failed, the error, Try again and Reload. */
export function RenderFailed({ error, retry }: { error: unknown; retry: () => void }) {
  const { t } = useT();
  return (
    <section role="alert" className="mx-auto mt-16 max-w-[560px] rounded-md border border-line bg-raised-2/40 p-6">
      <h2 className="text-[15px] font-semibold text-ink">{t("app.page_failed")}</h2>
      <p className="mt-1.5 text-[13px] text-ink-2">{t("app.page_failed_body")}</p>
      <pre className="mt-3 max-h-40 overflow-auto rounded-sm bg-black/20 p-2 font-mono text-[11px] whitespace-pre-wrap text-ink-3">{errText(error)}</pre>
      <div className="mt-4 flex gap-2">
        <Button variant="primary" size="sm" onClick={retry}>
          {t("app.try_again")}
        </Button>
        <Button variant="ghost" size="sm" onClick={() => location.reload()}>
          {t("app.reload")}
        </Button>
      </div>
    </section>
  );
}
