import { useCallback, useEffect, useState } from "react";
import { api, RecordSummary, Register, SoftwareQuery } from "./api";
import { Dict } from "./i18n";

const LIMIT = 500;
const day = (s: string | null) => (s ? s.slice(0, 10) : "—");

interface Props {
  t: Dict;
  onError: (message: string) => void;
  download: (name: string, text: string, mime: string) => void;
}

export default function RegisterTab({ t, onError, download }: Props) {
  const [query, setQuery] = useState<SoftwareQuery>({ text: "", from: "", below: "", present_only: false });
  const [data, setData] = useState<Register | null>(null);
  const [busy, setBusy] = useState(false);
  const [summary, setSummary] = useState<RecordSummary | null>(null);

  const search = useCallback(
    () => api.softwareSearch(query).then(setData).catch((e) => onError(String(e))),
    [query, onError],
  );

  useEffect(() => {
    const timer = setTimeout(search, 250);
    return () => clearTimeout(timer);
  }, [search]);

  const scan = async () => {
    setBusy(true);
    try { setSummary(await api.softwareRecord()); await search(); } catch (e) { onError(String(e)); } finally { setBusy(false); }
  };

  const field = (k: "text" | "from" | "below", label: string) => (
    <input type="search" placeholder={label} title={label} value={query[k]} onChange={(e) => setQuery((q) => ({ ...q, [k]: e.target.value }))} />
  );

  const empty = data && data.sources.length === 0;
  const failed = data?.sources.filter((s) => s.error) ?? [];

  return (
    <main>
      <p className="muted">{t.gIntro}</p>
      <section className="toolbar">
        {field("text", t.gName)}
        {field("from", t.gFrom)}
        {field("below", t.gBelow)}
        <label className="chk"><input type="checkbox" checked={query.present_only} onChange={(e) => setQuery((q) => ({ ...q, present_only: e.target.checked }))} /> {t.gPresent}</label>
        <button className="primary" disabled={busy} onClick={scan}>{busy ? t.gScanning : t.gScan}</button>
        <button disabled={!data?.rows.length} onClick={() => api.softwareCsv(query).then((c) => download("updatehub-register.csv", c, "text/csv")).catch((e) => onError(String(e)))}>{t.exportCsv}</button>
        <button disabled={!data?.rows.length} onClick={() => download("updatehub-register.json", JSON.stringify(data?.rows, null, 2), "application/json")}>{t.exportJson}</button>
      </section>
      {summary && <p className="muted small">{summary.present} {t.gResult} · {summary.added} {t.gNew} · {summary.removed} {t.gRemoved}</p>}
      {empty && <p className="muted">{t.gNever}</p>}
      {data && !empty && (
        <>
          <details className="small muted">
            <summary>{t.gSince} {day(data.sources.map((s) => s.first_ok).filter(Boolean).sort()[0] ?? null)} · {data.rows.length} {t.gShown}</summary>
            {data.sources.map((s) => <div key={s.source}>{s.source}: {t.gSince.toLowerCase()} {day(s.first_ok)}, {t.gScanned} {day(s.last_ok)}</div>)}
          </details>
          {failed.length > 0 && <p className="small err-text">{t.gFailed}: {failed.map((s) => s.source).join(", ")}</p>}
          <table>
            <thead><tr><th>{t.name}</th><th>{t.gVersion}</th><th>{t.gSource}</th><th>{t.gFirst}</th><th>{t.gLast}</th><th>{t.gState}</th></tr></thead>
            <tbody>
              {data.rows.slice(0, LIMIT).map((r) => (
                <tr key={`${r.source}|${r.item}|${r.version}|${r.first_seen}`}>
                  <td title={r.item}>{r.name}<div className="muted small">{r.publisher}</div></td>
                  <td className="mono small">{r.version || "—"}{r.check_manually && <div className="badge minor" title={t.gCheckHint}>{t.gCheck}</div>}</td>
                  <td className="small">{r.source}</td>
                  <td className="mono small">{day(r.first_seen)}</td>
                  <td className="mono small">{day(r.last_seen)}</td>
                  <td className="small">{r.removed_at ? `${t.gGone} ${day(r.removed_at)}` : t.gHere}</td>
                </tr>
              ))}
              {!data.rows.length && <tr><td className="empty" colSpan={6}>{t.gEmpty}</td></tr>}
            </tbody>
          </table>
          {data.rows.length > LIMIT && <p className="muted small">{t.gMore}</p>}
        </>
      )}
    </main>
  );
}
