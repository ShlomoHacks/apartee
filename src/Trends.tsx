import { useEffect, useState } from "react";
import { api } from "./api";
import type { Topic, Trends } from "./api";
import { formatRelative } from "./format";
import { t, tp } from "./i18n";
import { IconAlert, IconBack, IconCheck } from "./icons";
import { RowsLoading, Segmented } from "./ui";

type Period = "30" | "90" | "0";

/** What comes up most across calls: questions, concerns and competitors. */
export function TrendsView({
  onOpenRecording,
  onBack,
}: {
  onOpenRecording: (projectId: string, recordingId: string) => void;
  /** Shown from the Questions page: the way back to the questions. */
  onBack?: () => void;
}) {
  const [period, setPeriod] = useState<Period>("90");
  const [data, setData] = useState<Trends | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
  }, []);
  useEffect(() => {
    setData(null);
    setError(null);
    // A failure is said, not shown as "No calls in this period" (audit F.7).
    api.getTrends(Number(period)).then(setData).catch((e) => setError(String(e)));
  }, [period]);

  return (
    <>
      <div className="toolbar">
        <div className="inline">
          {onBack && (
            <button className="btn" onClick={onBack}>
              <IconBack width={16} height={16} /> {t("Back to questions")}
            </button>
          )}
          <Segmented
            label={t("Period")}
            value={period}
            onChange={setPeriod}
            options={[
              { value: "30", label: t("30 days") },
              { value: "90", label: t("90 days") },
              { value: "0", label: t("All time") },
            ]}
          />
        </div>
        {data && (
          <span className="hint-text">{tp(data.calls, "{n} call", "{n} calls")}</span>
        )}
      </div>
      {error && (
        <p className="error-text" role="alert">
          {t("Trends couldn't be worked out ({error}).", { error })}
        </p>
      )}
      {!data ? (
        // Loading (a failure is said just above).
        !error && (
          <section className="group">
            <div className="group-body">
              <RowsLoading />
            </div>
          </section>
        )
      ) : data.calls === 0 ? (
        <div className="panel empty-state">
          <div className="row-label">{t("No calls in this period.")}</div>
        </div>
      ) : (
        <div className="trends">
          <TopicList
            title={t("Questions prospects ask most")}
            topics={data.questions}
            showAnswered
            onOpen={onOpenRecording}
            empty={t("No questions yet.")}
          />
          <TopicList
            title={t("Concerns and objections")}
            topics={data.concerns}
            onOpen={onOpenRecording}
            empty={t("No concerns yet.")}
          />
          <TopicList title={t("Competitors mentioned")} topics={data.competitors} onOpen={onOpenRecording} empty={t("No competitors yet.")} />
        </div>
      )}
    </>
  );
}

function TopicList({
  title,
  topics,
  showAnswered,
  onOpen,
  empty,
}: {
  title: string;
  topics: Topic[];
  showAnswered?: boolean;
  onOpen: (projectId: string, recordingId: string) => void;
  empty: string;
}) {
  const max = Math.max(1, ...topics.map((x) => x.calls));
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{title}</h2>
      </div>
      <div className="group-body">
        {topics.length === 0 ? (
          <p className="empty-row">{empty}</p>
        ) : (
          topics.map((x, i) => (
            <button key={i} className="row clickable topic" onClick={() => onOpen(x.project_id, x.recording_id)}>
              <div className="row-text">
                <div className="row-label clamp-2">{x.label}</div>
                {x.variants.length > 0 && <div className="row-desc clamp-2">{t("Also: {list}", { list: x.variants.map((v) => `“${v}”`).join(" · ") })}</div>}
                <div className="row-desc">
                  {x.prospects.join(", ")} · {formatRelative(x.last_at)}
                  {showAnswered &&
                    (x.answered === 0 ? (
                      <span className="overdue-tag never">
                        {" · "}
                        <IconAlert width={12} height={12} /> {t("never answered")}
                      </span>
                    ) : x.answered < x.times ? (
                      ` · ${t("answered {a} of {n} times", { a: x.answered, n: x.times })}`
                    ) : (
                      <span className="topic-ok" role="img" aria-label={t("always answered")} title={t("always answered")}>
                        {" · "}
                        <IconCheck width={12} height={12} />
                      </span>
                    ))}
                </div>
              </div>
              {/* How many calls it came up on: the number, and a bar against the top row. */}
              <div className="topic-count" role="img" aria-label={tp(x.calls, "{n} call", "{n} calls")} title={tp(x.calls, "{n} call", "{n} calls")}>
                <span className="topic-n">{x.calls}</span>
                <span className="topic-bar" style={{ width: `${Math.round((x.calls / max) * 100)}%` }} />
              </div>
            </button>
          ))
        )}
      </div>
    </section>
  );
}
