// Error reports consent: the first-open dialog and the pieces Settings > Data & privacy reuses (what a report
// contains, an example). The rules live in src-tauri/src/error_reports.rs; this only asks and shows. There are two
// consents, crash reports (the engine) and launcher error reports; the dialog answers both at once.

import { ChevronRight } from "./lucide";

import { useT } from "../i18n";
import type { ConsentKind, ErrorReport } from "../types";
import { Button, Dialog } from "./ui";

/** What a report contains, field by field (`error_reports::Report`): one kind's fields, or both kinds'. */
export function ReportContents({ kind }: { kind?: ConsentKind }) {
  const { t, rich } = useT();
  const engine = kind !== "launcher";
  return (
    <ul className="flex list-disc flex-col gap-1 pl-4 text-[13px] leading-relaxed text-ink-2 marker:text-ink-3">
      <li>{t("reports.item_versions")}</li>
      <li>{kind === "crash" ? t("reports.item_failure_crash") : kind === "launcher" ? t("reports.item_failure_launcher") : t("reports.item_failure")}</li>
      {engine && <li>{rich("reports.item_output")}</li>}
      {engine && <li>{t("reports.item_mods")}</li>}
      <li>{t("reports.item_install")}</li>
      <li>{t("reports.item_time")}</li>
    </ul>
  );
}

/** The example report as JSON, collapsed until opened. The JSON is what is sent, so it is never translated. */
export function ReportExample({ report, open }: { report: ErrorReport; open?: boolean }) {
  const { t } = useT();
  return (
    <details className="group rounded-md bg-[#0f0a08] shadow-[inset_0_1px_3px_rgb(0_0_0/0.6)]" open={open}>
      <summary className="flex cursor-pointer list-none items-center gap-1.5 px-3 py-2 text-xs text-ink-2 select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3.5 text-ink-3 transition-transform duration-150 group-open:rotate-90" />
        {t("reports.example")}
      </summary>
      <pre className="max-h-64 overflow-auto px-4 pb-3 font-mono text-[11px] leading-[1.6] whitespace-pre text-ink-2" data-selectable>
        {JSON.stringify(report, null, 2)}
      </pre>
    </details>
  );
}

/** Asked once, on the first open, for both kinds. Only "Send error reports" grants; "Don't send" has the focus
 *  and is saved; closing the dialog or pressing Escape answers nothing, so nothing is sent and the launcher asks
 *  again next time. */
export function ErrorReportsDialog({ example, onAnswer, onDismiss }: { example: ErrorReport; onAnswer: (granted: boolean) => void; onDismiss: () => void }) {
  const { t } = useT();
  return (
    <Dialog open onClose={onDismiss} labelledBy="error-reports-title" backdropClassName="p-6" className="flex max-h-full w-[540px] flex-col rounded-md border border-line-2 bg-raised">
      <div className="overflow-y-auto p-5">
        <h3 id="error-reports-title" className="text-[15px] font-semibold text-ink">
          {t("reports.title")}
        </h3>
        <p className="mt-2 text-[13px] leading-relaxed text-ink-2">{t("reports.intro")}</p>
        <h4 className="mt-4 mb-1.5 text-xs font-medium text-ink-3">{t("reports.contains")}</h4>
        <ReportContents />
        <p className="mt-3 text-[13px] leading-relaxed text-ink-2">{t("reports.excludes")}</p>
        <div className="mt-4">
          <ReportExample report={example} />
        </div>
        <p className="mt-4 text-xs text-ink-3">{t("reports.change_later")}</p>
      </div>
      <div className="flex justify-end gap-2 border-t border-line px-5 py-4">
        <Button data-autofocus="" onClick={() => onAnswer(false)}>
          {t("reports.dont_send")}
        </Button>
        <Button variant="primary" onClick={() => onAnswer(true)}>
          {t("reports.send")}
        </Button>
      </div>
    </Dialog>
  );
}
