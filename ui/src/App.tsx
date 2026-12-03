import { useCallback, useEffect, useMemo, useState } from "react";
import {
  api, Inventory, InventoryApp, VersionHint, UnusedReport, UnusedApp, AppUpdateInfo, AdapterReport, CommandRecord, Config, ProjectReport, Mode, OperationRecord, OpResult, Outdated, OutdatedRow, Rule,
} from "./api";
import { listen } from "@tauri-apps/api/event";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { Lang, tr } from "./i18n";
import RegisterTab from "./RegisterTab";

type Tab = "updates" | "history" | "logs" | "projects" | "installed" | "register" | "unused" | "settings";
type SortCol = "name" | "adapter" | "current" | "available" | "change" | "mode";
const MODES: Mode[] = ["notify", "auto", "ignore", "pin"];
const MAJORISH = (r: Outdated) => r.change === "major" || r.change === "unknown";
const key = (r: Outdated) => `${r.adapter}:${r.id}`;

function download(name: string, text: string, mime: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([text], { type: mime }));
  a.download = name;
  a.click();
  URL.revokeObjectURL(a.href);
}

interface Pending {
  items: Outdated[];
  kind: "selected" | "safe";
  preview: OpResult[];
  ignoreRunning: boolean;
}

export default function App() {
  const [config, setConfig] = useState<Config | null>(null);
  const [reports, setReports] = useState<AdapterReport[]>([]);
  const [loading, setLoading] = useState(false);
  const [checked, setChecked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("updates");
  const [filter, setFilter] = useState("");
  const [source, setSource] = useState("");
  const [sort, setSort] = useState<{ col: SortCol; dir: 1 | -1 }>({ col: "name", dir: 1 });
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [dryRun, setDryRun] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [result, setResult] = useState<OpResult[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [ops, setOps] = useState<OperationRecord[]>([]);
  const [cmds, setCmds] = useState<CommandRecord[]>([]);
  const [projReports, setProjReports] = useState<ProjectReport[] | null>(null);
  const [scanning, setScanning] = useState(false);
  const [inv, setInv] = useState<Inventory | null>(null);
  const [invBusy, setInvBusy] = useState(false);
  const [invFilter, setInvFilter] = useState<"all" | "unused" | "no_data" | "unmanaged" | "components">("all");
  const [invQuery, setInvQuery] = useState("");
  const [hints, setHints] = useState<VersionHint[] | null>(null);
  const [hintBusy, setHintBusy] = useState(false);
  const [unusedRep, setUnusedRep] = useState<UnusedReport | null>(null);
  const [unusedBusy, setUnusedBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [rbIds, setRbIds] = useState<Set<number>>(new Set());
  const [rb, setRb] = useState<{ id: number; preview: OpResult } | null>(null);
  const [appUpd, setAppUpd] = useState<AppUpdateInfo | null>(null);

  const lang: Lang = config?.language === "en" ? "en" : "pl";
  const t = tr(lang);

  useEffect(() => {
    api.getConfig().then(setConfig).catch((e) => setError(String(e)));
  }, []);

  useEffect(() => {
    const th = config?.theme ?? "system";
    if (th === "system") document.documentElement.removeAttribute("data-theme");
    else document.documentElement.setAttribute("data-theme", th);
    document.documentElement.lang = lang;
  }, [config?.theme, lang]);

  const check = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setReports(await api.checkAll());
      setChecked(true);
      setSelected(new Set());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => { check(); }, [check]);

  // Background cycles (scheduler / tray "Check now") push fresh reports.
  useEffect(() => {
    const un = listen<AdapterReport[]>("checked", (e) => { setReports(e.payload); setChecked(true); });
    return () => { un.then((f) => f()); };
  }, []);

  useEffect(() => {
    if (tab === "history") {
      api.operations(500).then(setOps).catch((e) => setError(String(e)));
      api.rollbackableOps(500).then((l) => setRbIds(new Set(l))).catch(() => {});
    }
    if (tab === "logs") api.commandLog(300).then(setCmds).catch((e) => setError(String(e)));
  }, [tab, result]);

  const saveConfig = async (c: Config) => {
    setConfig(c);
    try { await api.setConfig(c); } catch (e) { setError(String(e)); }
  };

  const effectiveMode = (r: Outdated): Mode =>
    config?.packages[key(r)]?.mode ?? config?.adapters[r.adapter]?.mode ?? config?.default_rule.mode ?? "notify";

  const rows: OutdatedRow[] = useMemo(() => {
    const all = reports.flatMap((r) => r.outdated);
    const f = filter.trim().toLowerCase();
    const out = all
      .filter((r) => !source || r.adapter === source)
      .filter((r) => !f || r.name.toLowerCase().includes(f) || r.id.toLowerCase().includes(f));
    const val = (r: OutdatedRow) => (sort.col === "mode" ? effectiveMode(r) : (r as any)[sort.col] as string);
    return [...out].sort((a, b) => val(a).localeCompare(val(b), undefined, { numeric: true }) * sort.dir);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reports, filter, source, sort, config]);

  const totals = useMemo(() => {
    const ok = reports.filter((r) => r.state === "ok");
    const installed = ok.reduce((n, r) => n + (r.installed ?? 0), 0);
    const outdated = ok.reduce((n, r) => n + r.outdated.length, 0);
    return { upToDate: Math.max(0, installed - outdated), outdated, errors: reports.filter((r) => r.state === "error").length };
  }, [reports]);

  const setPackageMode = (r: Outdated, mode: Mode) => {
    if (!config) return;
    const prev: Rule = config.packages[key(r)] ?? { mode, allow_major: false, pin_version: null };
    saveConfig({ ...config, packages: { ...config.packages, [key(r)]: { ...prev, mode, pin_version: mode === "pin" ? r.current : null } } });
  };

  const setAdapterRule = (id: string, patch: Partial<Rule>) => {
    if (!config) return;
    const prev: Rule = config.adapters[id] ?? { ...config.default_rule };
    saveConfig({ ...config, adapters: { ...config.adapters, [id]: { ...prev, ...patch } } });
  };

  // Every real upgrade is previewed (dry-run) first, so the user confirms the exact commands.
  const requestUpgrade = async (items: Outdated[], kind: "selected" | "safe") => {
    if (!items.length) return;
    setBusy(true);
    setError(null);
    try {
      const preview = await api.upgrade(items, kind, true, false);
      if (dryRun) setResult(preview);
      else setPending({ items, kind, preview, ignoreRunning: false });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const setIgnoreRunning = async (v: boolean) => {
    if (!pending) return;
    try {
      const preview = await api.upgrade(pending.items, pending.kind, true, v);
      setPending({ ...pending, preview, ignoreRunning: v });
    } catch (e) {
      setError(String(e));
    }
  };

  const addProjectFolder = async () => {
    if (!config) return;
    const dir = await pickFolder({ directory: true, multiple: false });
    if (typeof dir === "string" && !config.projects.includes(dir)) saveConfig({ ...config, projects: [...config.projects, dir] });
  };

  const removeProjectFolder = (dir: string) => {
    if (config) saveConfig({ ...config, projects: config.projects.filter((p) => p !== dir) });
  };

  const scanProjects = async () => {
    setScanning(true);
    setError(null);
    try { setProjReports(await api.scanProjects()); } catch (e) { setError(String(e)); } finally { setScanning(false); }
  };

  // Self-update: only checks; installation happens on a click.
  useEffect(() => {
    if (config?.updater.enabled && config.updater.endpoint) api.checkAppUpdate().then(setAppUpd).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [config?.updater.enabled, config?.updater.endpoint]);

  const requestRollback = async (id: number) => {
    setBusy(true);
    try { setRb({ id, preview: await api.rollback(id, true) }); } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };

  const confirmRollback = async () => {
    if (!rb) return;
    const id = rb.id;
    setRb(null);
    setBusy(true);
    try {
      setResult([await api.rollback(id, false)]);
      api.operations(500).then(setOps);
      api.rollbackableOps(500).then((l) => setRbIds(new Set(l)));
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };

  const loadInventory = async () => {
    setInvBusy(true);
    setError(null);
    try { setInv(await api.inventory(config?.unused.threshold_days ?? 365)); setHints(null); } catch (e) { setError(String(e)); } finally { setInvBusy(false); }
  };

  const findHints = async () => {
    if (!inv) return;
    setHintBusy(true);
    setError(null);
    try {
      const todo = inv.apps.filter((a) => !a.managed_by && !a.component).map((a) => [a.name, a.version, a.publisher] as [string, string, string]);
      setHints(await api.versionHints(todo));
    } catch (e) { setError(String(e)); } finally { setHintBusy(false); }
  };

  const keepInv = (a: InventoryApp) => {
    if (!config) return;
    saveConfig({ ...config, unused: { ...config.unused, keep: [...config.unused.keep, a.key] } });
    setInv((i) => i && { ...i, apps: i.apps.map((x) => (x.key === a.key ? { ...x, kept: true } : x)) });
  };

  const copyInv = async (a: InventoryApp) => {
    try { await navigator.clipboard.writeText(a.uninstall_hint); setCopied(a.key); setTimeout(() => setCopied(null), 1500); } catch { /* clipboard unavailable */ }
  };

  const findUnused = async (days?: number) => {
    setUnusedBusy(true);
    setError(null);
    try { setUnusedRep(await api.unusedApps(days ?? config?.unused.threshold_days ?? 365)); } catch (e) { setError(String(e)); } finally { setUnusedBusy(false); }
  };

  const keepApp = (a: UnusedApp) => {
    if (!config) return;
    saveConfig({ ...config, unused: { ...config.unused, keep: [...config.unused.keep, a.key] } });
    setUnusedRep((r) => r && { ...r, unused: r.unused.filter((x) => x.key !== a.key), no_data: r.no_data.filter((x) => x.key !== a.key), cli_like: r.cli_like.filter((x) => x.key !== a.key), kept: r.kept + 1 });
  };

  const copyHint = async (a: UnusedApp) => {
    try { await navigator.clipboard.writeText(a.uninstall_hint); setCopied(a.key); setTimeout(() => setCopied(null), 1500); } catch { /* clipboard unavailable */ }
  };

  const setSchedule = (patch: Partial<Config["schedule"]>) => {
    if (config) saveConfig({ ...config, schedule: { ...config.schedule, ...patch } });
  };

  const confirmUpgrade = async () => {
    if (!pending) return;
    const p = pending;
    setPending(null);
    setBusy(true);
    try {
      setResult(await api.upgrade(p.items, p.kind, false, p.ignoreRunning));
      await check();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const selectedItems = rows.filter((r) => selected.has(key(r)));
  const safeItems = reports.flatMap((r) => r.outdated).filter((r) => !r.informational && !MAJORISH(r) && effectiveMode(r) !== "pin");
  const toggle = (k: string) => setSelected((s) => { const n = new Set(s); n.has(k) ? n.delete(k) : n.add(k); return n; });
  const sortBy = (col: SortCol) => setSort((s) => ({ col, dir: s.col === col ? (-s.dir as 1 | -1) : 1 }));
  const Th = ({ col, children }: { col: SortCol; children: string }) => (
    <th className="sortable" onClick={() => sortBy(col)}>{children}{sort.col === col ? (sort.dir === 1 ? " ▲" : " ▼") : ""}</th>
  );

  return (
    <div className="app">
      <header>
        <h1>UpdateHub</h1>
        <nav>
          {(["updates", "history", "logs", "projects", "installed", "register", "unused", "settings"] as Tab[]).map((x) => (
            <button key={x} className={tab === x ? "tab active" : "tab"} onClick={() => setTab(x)}>{x === "unused" ? t.unusedTab : x === "installed" ? t.installedTab : x === "register" ? t.registerTab : t[x]}</button>
          ))}
        </nav>
        <div className="spacer" />
        <select value={config?.theme ?? "system"} title={t.theme} onChange={(e) => config && saveConfig({ ...config, theme: e.target.value })}>
          <option value="system">◐ system</option><option value="light">☀ light</option><option value="dark">☾ dark</option>
        </select>
        <select value={lang} title={t.lang} onChange={(e) => config && saveConfig({ ...config, language: e.target.value })}>
          <option value="pl">PL</option><option value="en">EN</option>
        </select>
      </header>

      {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
      {appUpd && (
        <div className="banner">
          {t.updAvail}: <b>{appUpd.version}</b> ({appUpd.current})
          <button className="primary" disabled={busy} onClick={() => { setBusy(true); api.installAppUpdate().catch((e) => { setError(String(e)); setBusy(false); }); }}>{t.updInstall}</button>
        </div>
      )}

      {tab === "updates" && (
        <main>
          <section className="stats">
            <div className="stat ok"><b>{totals.upToDate}</b>{t.upToDate}</div>
            <div className="stat warn"><b>{totals.outdated}</b>{t.outdated}</div>
            <div className="stat bad"><b>{totals.errors}</b>{t.errors}</div>
          </section>

          <section className="adapters">
            {reports.map((r) => {
              const off = r.state === "unavailable" || r.state === "unsupported";
              const rule = config?.adapters[r.id] ?? config?.default_rule;
              if (r.state === "unsupported") return null;
              return (
                <div key={r.id} className={`card ${off ? "off" : ""} ${source === r.id ? "sel" : ""}`}
                     onClick={() => !off && setSource(source === r.id ? "" : r.id)}>
                  <div className="card-title">{r.name}</div>
                  {off && <div className="muted">{t.notInstalled}</div>}
                  {r.state === "error" && <div className="err-text" title={r.error ?? ""}>{t.states.error}: {r.error?.slice(0, 80)}</div>}
                  {r.state === "ok" && <div className="muted">{r.installed ?? "?"} {t.installed} · <b>{r.outdated.length}</b> {t.outdatedN}</div>}
                  {r.state === "ok" && rule && (
                    <div className="card-policy" onClick={(e) => e.stopPropagation()}>
                      <select value={rule.mode} title={t.adapterPolicy} onChange={(e) => setAdapterRule(r.id, { mode: e.target.value as Mode })}>
                        {MODES.map((m) => <option key={m} value={m}>{t.modes[m]}</option>)}
                      </select>
                      {rule.mode === "auto" && (
                        <label><input type="checkbox" checked={rule.allow_major} onChange={(e) => setAdapterRule(r.id, { allow_major: e.target.checked })} /> {t.allowMajor}</label>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </section>

          <section className="toolbar">
            <button onClick={check} disabled={loading || busy}>{loading ? t.checking : t.check}</button>
            <input placeholder={t.filter} value={filter} onChange={(e) => setFilter(e.target.value)} />
            <select value={source} onChange={(e) => setSource(e.target.value)}>
              <option value="">{t.allSources}</option>
              {reports.filter((r) => r.state === "ok").map((r) => <option key={r.id} value={r.id}>{r.name}</option>)}
            </select>
            <div className="spacer" />
            <label className="chk"><input type="checkbox" checked={dryRun} onChange={(e) => setDryRun(e.target.checked)} /> {t.dryRun}</label>
            <button disabled={busy || !selectedItems.length} onClick={() => requestUpgrade(selectedItems, "selected")}>{t.updateSelected} ({selectedItems.length})</button>
            <button className="primary" disabled={busy || !safeItems.length} onClick={() => requestUpgrade(safeItems, "safe")}>{t.updateSafe} ({safeItems.length})</button>
          </section>

          <table>
            <thead>
              <tr>
                <th />
                <Th col="name">{t.name}</Th><Th col="adapter">{t.source}</Th><Th col="current">{t.current}</Th>
                <Th col="available">{t.available}</Th><Th col="change">{t.change}</Th><Th col="mode">{t.policy}</Th><th />
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={key(r)}>
                  <td><input type="checkbox" disabled={r.informational} checked={selected.has(key(r))} onChange={() => toggle(key(r))} /></td>
                  <td title={r.id}>{r.name}<div className="muted small">{r.id}</div></td>
                  <td>{r.adapter}</td>
                  <td className="mono">{r.current}</td>
                  <td className="mono">{r.available}</td>
                  <td><span className={`badge ${r.change}`}>{t.changes[r.change]}</span></td>
                  <td>
                    {r.informational ? <span className="muted" title={r.kind === "unconfirmed" ? t.unconfirmedHint : undefined}>{r.kind === "unconfirmed" ? t.unconfirmed : t.infoOnly}</span> : (
                      <select value={effectiveMode(r)} onChange={(e) => setPackageMode(r, e.target.value as Mode)}>
                        {MODES.map((m) => <option key={m} value={m}>{t.modes[m]}</option>)}
                      </select>
                    )}
                  </td>
                  <td><button disabled={busy || r.informational} onClick={() => requestUpgrade([r], "selected")}>{t.update}</button></td>
                </tr>
              ))}
              {!rows.length && (
                <tr><td colSpan={8} className="empty">{checked ? t.nothing : t.noData}</td></tr>
              )}
            </tbody>
          </table>
        </main>
      )}

      {tab === "history" && (
        <main>
          <p className="muted small">{t.rbNote}</p>
          <section className="toolbar">
            <button onClick={async () => download("updatehub-history.csv", await api.operationsCsv(10000), "text/csv")}>{t.exportCsv}</button>
            <button onClick={() => download("updatehub-history.json", JSON.stringify(ops, null, 2), "application/json")}>{t.exportJson}</button>
          </section>
          <table>
            <thead><tr><th>{t.time}</th><th>{t.source}</th><th>{t.name}</th><th>{t.current}</th><th>{t.available}</th><th>{t.status}</th><th>{t.message}</th><th /></tr></thead>
            <tbody>
              {ops.map((o) => (
                <tr key={o.id}>
                  <td className="mono small">{o.ts.replace("T", " ").slice(0, 19)}</td><td>{o.adapter}</td><td>{o.package}</td>
                  <td className="mono">{o.from_version}</td><td className="mono">{o.to_version}</td>
                  <td><span className={`badge st-${o.status}`}>{o.status}</span></td>
                  <td className="small">{o.message}</td>
                  <td>{rbIds.has(o.id) && <button disabled={busy} onClick={() => requestRollback(o.id)}>{t.rbButton}</button>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </main>
      )}

      {tab === "logs" && (
        <main>
          {cmds.map((c) => (
            <details key={c.id} className="log">
              <summary>
                <span className="mono small">{c.ts.replace("T", " ").slice(0, 19)}</span>{" "}
                <span className={`badge ${c.exit_code === 0 ? "st-success" : "st-failed"}`}>{c.timed_out ? "timeout" : `${t.exitCode} ${c.exit_code ?? "—"}`}</span>{" "}
                <code>{c.cmdline}</code> <span className="muted small">{c.duration_ms} ms</span>
              </summary>
              {c.stdout && <pre>{c.stdout}</pre>}
              {c.stderr && <pre className="err-text">{c.stderr}</pre>}
            </details>
          ))}
        </main>
      )}

      {tab === "projects" && config && (
        <main>
          <p className="muted">{t.pReadOnly}</p>
          <section className="toolbar">
            <button onClick={addProjectFolder}>{t.pAdd}</button>
            <button className="primary" disabled={scanning || !config.projects.length} onClick={scanProjects}>{scanning ? t.pScanning : t.pScan}</button>
            <div className="spacer" />
            <label className="chk"><input type="checkbox" checked={config.audit.native} onChange={(e) => saveConfig({ ...config, audit: { ...config.audit, native: e.target.checked } })} /> {t.pNative}</label>
            <label className="chk"><input type="checkbox" checked={config.audit.osv} onChange={(e) => saveConfig({ ...config, audit: { ...config.audit, osv: e.target.checked } })} /> {t.pOsv}</label>
          </section>
          <p className="muted small">{t.pOsvHint}</p>
          {!config.projects.length && <p className="empty">{t.pNone}</p>}
          <ul className="folders">
            {config.projects.map((p) => (
              <li key={p}><code>{p}</code> <button className="link" title={t.pRemove} onClick={() => removeProjectFolder(p)}>✕</button></li>
            ))}
          </ul>
          {config.projects.length > 0 && !projReports && <p className="muted">{t.pNoScan}</p>}
          {projReports?.map((p) => (
            <div key={p.path} className="card proj">
              <div className="card-title"><code>{p.path}</code></div>
              {p.ecosystems.map((e) => (
                <div key={e.kind + e.manifest} className="eco">
                  <div>
                    <span className="badge">{e.kind}</span> <span className="muted small">{e.manifest}</span>{" "}
                    {e.deps_total} {t.pDeps} · <b>{e.outdated.length}</b> {t.pOutdated} ·{" "}
                    <b className={e.vulns.length ? "err-text" : ""}>{e.vulns.length}</b> {t.pVulns}
                  </div>
                  {e.error && <div className="err-text small">{e.error}</div>}
                  {e.outdated.length > 0 && (
                    <table className="mini"><tbody>
                      {e.outdated.map((d) => (
                        <tr key={d.name}><td>{d.name}{d.dev ? <span className="muted small"> ({t.pDev})</span> : ""}</td>
                          <td className="mono">{d.current}</td><td className="mono">{d.latest}</td>
                          <td><span className={`badge ${d.change}`}>{t.changes[d.change]}</span></td></tr>
                      ))}
                    </tbody></table>
                  )}
                  {e.vulns.length > 0 && (
                    <table className="mini"><tbody>
                      {e.vulns.map((v) => (
                        <tr key={v.package + v.id}><td>{v.package}</td><td className="mono">{v.version}</td>
                          <td className="mono">{v.id}</td>
                          <td>{v.severity && <span className={`badge sev-${v.severity}`}>{v.severity}</span>}</td>
                          <td className="small muted">{v.source}{v.fix ? ` · ${t.pFix}: ${v.fix}` : ""}</td></tr>
                      ))}
                    </tbody></table>
                  )}
                  {e.notes.map((n, i) => <div key={i} className="muted small">• {n}</div>)}
                </div>
              ))}
            </div>
          ))}
        </main>
      )}

      {tab === "installed" && config && (
        <main>
          <p className="muted">{t.iIntro}</p>
          <section className="toolbar">
            <input type="search" placeholder={t.iSearch} value={invQuery} onChange={(e) => setInvQuery(e.target.value)} />
            <button className="primary" disabled={invBusy} onClick={loadInventory}>{invBusy ? t.iLoading : t.iLoad}</button>
            <button disabled={!inv || hintBusy} onClick={findHints}>{hintBusy ? t.iHinting : t.iHints}</button>
          </section>
          {inv && (() => {
            const q = invQuery.trim().toLowerCase();
            const hintOf = (a: InventoryApp) => hints?.find((h) => h.key === a.key);
            const shown = inv.apps.filter((a) => {
              if (q && !(a.name.toLowerCase().includes(q) || a.publisher.toLowerCase().includes(q))) return false;
              switch (invFilter) {
                case "components": return a.component;
                case "unused": return !a.component && !a.kept && a.status === "unused";
                case "no_data": return !a.component && !a.kept && (a.status === "no_data" || a.status === "cli");
                case "unmanaged": return !a.component && !a.managed_by;
                default: return !a.component;
              }
            });
            const mb = Math.round(shown.reduce((n, a) => n + (a.size_mb ?? 0), 0));
            return (
              <>
                <p className="muted small">{inv.apps.filter((a) => !a.component).length} {t.iCount} · {inv.managed} {t.iManagedCount} · {inv.unmanaged} {t.iUnmanagedCount} · {shown.length} / {mb} MB</p>
                <div className="toolbar">
                  {(["all", "unused", "no_data", "unmanaged", "components"] as const).map((f) => (
                    <button key={f} className={invFilter === f ? "tab active" : "tab"} onClick={() => setInvFilter(f)}>
                      {{ all: t.iAll, unused: t.iUnused, no_data: t.iNoData, unmanaged: t.iUnmanaged, components: t.iComponents }[f]}
                    </button>
                  ))}
                </div>
                {hints && <p className="muted small">{hints.length ? t.iHintNote : t.iHintNone}</p>}
                <table className="mini"><tbody>
                  {shown.map((a) => {
                    const h = hintOf(a);
                    return (
                      <tr key={a.key + a.version}>
                        <td>{a.name}<div className="muted small">{a.publisher}</div></td>
                        <td className="mono small">{a.version}{h && <div className="badge minor" title={t.iHintNote}>{t.iHintFound}: {h.candidate_version} ({h.candidate_id})</div>}</td>
                        <td className="small">{t.iManagedBy}: {a.managed_by ?? t.iNone}</td>
                        <td className="small">{a.last_used ? `${a.last_used} (${a.days_unused} ${t.uAgo})` : t.iNever}</td>
                        <td className="small">{a.size_mb ? `${a.size_mb} MB` : ""}</td>
                        <td>{!a.kept && <button onClick={() => keepInv(a)}>{t.uKeep}</button>} <button onClick={() => copyInv(a)} title={a.uninstall_hint}>{copied === a.key ? t.uCopied : t.uCopy}</button></td>
                      </tr>
                    );
                  })}
                  {!shown.length && <tr><td className="empty">{t.uEmpty}</td></tr>}
                </tbody></table>
                <p className="muted small">{inv.note}</p>
              </>
            );
          })()}
        </main>
      )}

      {tab === "register" && <RegisterTab t={t} onError={setError} download={download} />}

      {tab === "unused" && config && (
        <main>
          <p className="muted">{t.uIntro}</p>
          <section className="toolbar">
            <label className="chk">{t.uDays}: <input type="number" min={30} max={3650} value={config.unused.threshold_days}
              onChange={(e) => saveConfig({ ...config, unused: { ...config.unused, threshold_days: Math.max(30, Math.min(3650, Number(e.target.value) || 365)) } })} /></label>
            <button className="primary" disabled={unusedBusy} onClick={() => findUnused()}>{unusedBusy ? t.uScanning : t.uScan}</button>
          </section>
          {unusedRep && (
            <>
              <p className="muted small">{unusedRep.recent} {t.uRecent} · {unusedRep.kept} {t.uKept} · {t.uSummary}: {Math.round(unusedRep.unused.reduce((n, a) => n + (a.size_mb ?? 0), 0))} MB</p>
              {([["unused", t.uUnused, ""], ["no_data", t.uNoData, t.uNoDataHint], ["cli_like", t.uCli, t.uCliHint]] as const).map(([k, title, hint]) => {
                const list = unusedRep[k];
                return (
                  <div key={k} className="card proj">
                    <div className="card-title">{title} ({list.length})</div>
                    {hint && <div className="muted small">{hint}</div>}
                    {list.length === 0 ? <div className="muted small">{t.uEmpty}</div> : (
                      <table className="mini"><tbody>
                        {list.map((a) => (
                          <tr key={a.key}>
                            <td>{a.name}<div className="muted small">{a.publisher}{a.version ? ` · ${a.version}` : ""}</div></td>
                            <td className="small">{a.last_used ? `${t.uLast}: ${a.last_used} (${a.days_unused} ${t.uAgo})` : "—"}{a.run_count > 0 ? ` · ×${a.run_count}` : ""}</td>
                            <td className="small">{a.size_mb ? `${a.size_mb} MB` : ""}</td>
                            <td><button onClick={() => keepApp(a)}>{t.uKeep}</button> <button onClick={() => copyHint(a)} title={a.uninstall_hint}>{copied === a.key ? t.uCopied : t.uCopy}</button></td>
                          </tr>
                        ))}
                      </tbody></table>
                    )}
                  </div>
                );
              })}
              <p className="muted small">{unusedRep.note}</p>
            </>
          )}
        </main>
      )}

      {tab === "settings" && config && (
        <main className="settings">
          <fieldset>
            <legend>{t.sCheck}</legend>
            <label><input type="checkbox" checked={config.schedule.enabled} onChange={(e) => setSchedule({ enabled: e.target.checked })} /> {t.sEnabled}</label>
            <label>{t.sInterval}: <input type="number" min={1} max={168} value={config.check_interval_hours}
              onChange={(e) => saveConfig({ ...config, check_interval_hours: Math.max(1, Math.min(168, Number(e.target.value) || 1)) })} /></label>
            <label><input type="checkbox" checked={config.schedule.check_on_start} onChange={(e) => setSchedule({ check_on_start: e.target.checked })} /> {t.sOnStart}</label>
          </fieldset>
          <fieldset>
            <legend>{t.sAuto}</legend>
            <label><input type="checkbox" checked={config.schedule.auto_upgrade} onChange={(e) => setSchedule({ auto_upgrade: e.target.checked })} /> <b>{t.sMaster}</b></label>
            <p className="muted small">{t.sMasterHint}</p>
            <label><input type="checkbox" checked={config.schedule.window_enabled} onChange={(e) => setSchedule({ window_enabled: e.target.checked })} /> {t.sWindow}</label>
            <label className="indent">{t.sFrom} <input type="time" value={config.schedule.window_start} disabled={!config.schedule.window_enabled}
              onChange={(e) => setSchedule({ window_start: e.target.value })} /> {t.sTo} <input type="time" value={config.schedule.window_end} disabled={!config.schedule.window_enabled}
              onChange={(e) => setSchedule({ window_end: e.target.value })} /></label>
            <label><input type="checkbox" checked={config.schedule.allow_on_battery} onChange={(e) => setSchedule({ allow_on_battery: e.target.checked })} /> {t.sBattery}</label>
            <label><input type="checkbox" checked={config.schedule.allow_metered} onChange={(e) => setSchedule({ allow_metered: e.target.checked })} /> {t.sMetered}</label>
            <p className="muted small">{t.sRunning}</p>
          </fieldset>
          <fieldset>
            <legend>UpdateHub</legend>
            <label><input type="checkbox" checked={config.updater.enabled} onChange={(e) => saveConfig({ ...config, updater: { ...config.updater, enabled: e.target.checked } })} /> {t.sSelfUpd}</label>
            <label className="indent">{t.sSelfUpdUrl}: <input type="url" style={{ width: 340 }} placeholder="https://…/latest.json" value={config.updater.endpoint}
              onChange={(e) => saveConfig({ ...config, updater: { ...config.updater, endpoint: e.target.value } })} /></label>
            <p className="muted small">{t.sSelfUpdHint}</p>
          </fieldset>
          <fieldset>
            <legend>{t.sApp}</legend>
            <label><input type="checkbox" checked={config.schedule.notifications} onChange={(e) => setSchedule({ notifications: e.target.checked })} /> {t.sNotif}</label>
            <label><input type="checkbox" checked={config.schedule.autostart} onChange={(e) => setSchedule({ autostart: e.target.checked })} /> {t.sAutostart}</label>
          </fieldset>
        </main>
      )}

      {rb && (
        <div className="modal-bg">
          <div className="modal">
            <h2>{t.rbTitle}</h2>
            <p>{t.rbText}</p>
            <ResultList items={[rb.preview]} />
            <div className="modal-actions">
              <button onClick={() => setRb(null)}>{t.cancel}</button>
              <button className="primary" onClick={confirmRollback} disabled={rb.preview.status !== "dry-run"}>{t.confirm}</button>
            </div>
          </div>
        </div>
      )}

      {pending && (
        <div className="modal-bg">
          <div className="modal">
            <h2>{t.confirmTitle}</h2>
            <p>{t.confirmText}</p>
            {(pending.ignoreRunning || pending.preview.some((p) => p.status === "skipped-running")) && (
              <label className="chk"><input type="checkbox" checked={pending.ignoreRunning} onChange={(e) => setIgnoreRunning(e.target.checked)} /> {t.runningAnyway}</label>
            )}
            {pending.items.some(MAJORISH) && <p className="err-text">{t.majorWarn}</p>}
            <ResultList items={pending.preview} />
            <div className="modal-actions">
              <button onClick={() => setPending(null)}>{t.cancel}</button>
              <button className="primary" onClick={confirmUpgrade} disabled={!pending.preview.some((p) => p.status === "dry-run")}>{t.confirm}</button>
            </div>
          </div>
        </div>
      )}

      {result && (
        <div className="modal-bg">
          <div className="modal">
            <h2>{t.result}</h2>
            <ResultList items={result} />
            <div className="modal-actions"><button className="primary" onClick={() => setResult(null)}>{t.close}</button></div>
          </div>
        </div>
      )}
    </div>
  );
}

function ResultList({ items }: { items: OpResult[] }) {
  return (
    <div className="results">
      {items.map((r) => (
        <div key={r.key} className="result">
          <div><b>{r.package}</b> <span className="mono">{r.from} → {r.to}</span> <span className={`badge st-${r.status}`}>{r.status}</span></div>
          {r.commands.map((c, i) => <pre key={i} className="cmd">$ {c}</pre>)}
          {r.message && <div className="small err-text">{r.message}</div>}
        </div>
      ))}
    </div>
  );
}
