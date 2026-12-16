// The engine still downloading (build plan, card 7.1): a line on Home with
// the progress and time left; calls can start once it's ready.
import { useEffect, useState } from "react";
import { api, Status } from "./api";
import { timeLeft, useDownload } from "./Setup";
import { downloadErrorText, t } from "./i18n";

function Banner({ status }: { status: Status }) {
  const dl = useDownload(status);
  const [retrying, setRetrying] = useState(false);
  if (dl.installed) return null;
  // A download that failed said "downloading" for ever: say it stopped, with a way to start it again.
  if (dl.error)
    return (
      <div className="banner action warn" role="alert">
        <span>
          {t("Calls can't start: the speech model download stopped.")} {downloadErrorText(dl.error)}
        </span>
        <button
          className="btn quiet"
          disabled={retrying}
          onClick={() => {
            setRetrying(true);
            api.downloadModels().finally(() => setRetrying(false));
          }}
        >
          {retrying ? t("Starting…") : t("Try again")}
        </button>
      </div>
    );
  return (
    <div className="banner soft download-banner" role="status">
      {t("Speech model {pct}%", { pct: Math.round(dl.pct) })}
      {dl.secondsLeft !== null && ` · ${timeLeft(dl.secondsLeft)}`}
      <div className="progress" aria-hidden="true">
        <div style={{ width: `${dl.pct}%` }} />
      </div>
    </div>
  );
}

export function DownloadBanner() {
  const [status, setStatus] = useState<Status | null>(null);
  useEffect(() => {
    api
      .getStatus()
      .then(setStatus)
      .catch(() => {});
  }, []);
  if (!status || status.models_installed) return null;
  return <Banner status={status} />;
}
