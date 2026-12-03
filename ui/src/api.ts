import { invoke } from "@tauri-apps/api/core";

export type ChangeKind = "patch" | "minor" | "major" | "unknown";
export type Mode = "auto" | "notify" | "ignore" | "pin";

export interface Outdated {
  adapter: string;
  id: string;
  name: string;
  current: string;
  available: string;
  source: string | null;
  change: ChangeKind;
  kind: string | null;
  informational: boolean;
}

export interface OutdatedRow extends Outdated {
  mode: Mode;
  decision: string;
}

export interface AdapterReport {
  id: string;
  name: string;
  state: "ok" | "unavailable" | "unsupported" | "error";
  error: string | null;
  installed: number | null;
  outdated: OutdatedRow[];
  rollback: string;
}

export interface OpResult {
  key: string;
  adapter: string;
  package: string;
  from: string;
  to: string;
  status: string;
  commands: string[];
  message: string;
}

export interface Rule {
  mode: Mode;
  allow_major: boolean;
  pin_version: string | null;
}

export interface Schedule {
  enabled: boolean;
  check_on_start: boolean;
  autostart: boolean;
  notifications: boolean;
  auto_upgrade: boolean;
  window_enabled: boolean;
  window_start: string;
  window_end: string;
  allow_on_battery: boolean;
  allow_metered: boolean;
}

export interface DepOutdated { name: string; current: string; latest: string; change: ChangeKind; dev: boolean }
export interface Vuln { package: string; version: string; id: string; severity: string | null; summary: string | null; fix: string | null; source: string }
export interface EcoReport { kind: string; manifest: string; deps_total: number; outdated: DepOutdated[]; vulns: Vuln[]; notes: string[]; error: string | null }
export interface ProjectReport { path: string; ecosystems: EcoReport[] }
export interface Audit { native: boolean; osv: boolean }

export interface UnusedApp { key: string; name: string; version: string; publisher: string; last_used: string | null; days_unused: number | null; run_count: number; size_mb: number | null; install_date: string | null; uninstall_hint: string }
export interface UnusedReport { threshold_days: number; unused: UnusedApp[]; no_data: UnusedApp[]; cli_like: UnusedApp[]; recent: number; kept: number; note: string }
export interface InventoryApp { key: string; name: string; version: string; publisher: string; size_mb: number | null; install_date: string | null; last_used: string | null; days_unused: number | null; run_count: number; managed_by: string | null; package_id: string | null; component: boolean; status: "recent" | "unused" | "no_data" | "cli" | "new"; kept: boolean; uninstall_hint: string }
export interface Inventory { threshold_days: number; apps: InventoryApp[]; managed: number; unmanaged: number; note: string }
export interface VersionHint { key: string; name: string; installed: string; candidate_id: string; candidate_name: string; candidate_version: string }
export interface SoftwareRow { source: string; item: string; name: string; version: string; publisher: string; first_seen: string; last_seen: string; removed_at: string | null; check_manually: boolean }
export interface SourceStatus { source: string; first_ok: string | null; last_ok: string | null; error: string | null }
export interface SoftwareQuery { text: string; from: string; below: string; present_only: boolean }
export interface Register { rows: SoftwareRow[]; sources: SourceStatus[] }
export interface RecordSummary { sources_ok: number; failed: string[]; present: number; added: number; removed: number }
export interface UnusedCfg { threshold_days: number; keep: string[] }

export interface AppUpdateInfo { current: string; version: string; notes: string | null }
export interface SelfUpdate { enabled: boolean; endpoint: string }

export interface Config {
  unused: UnusedCfg;
  updater: SelfUpdate;
  projects: string[];
  audit: Audit;
  language: string;
  theme: string;
  check_interval_hours: number;
  schedule: Schedule;
  default_rule: Rule;
  adapters: Record<string, Rule>;
  packages: Record<string, Rule>;
}

export interface OperationRecord {
  id: number;
  ts: string;
  adapter: string;
  package: string;
  from_version: string;
  to_version: string;
  origin: string;
  status: string;
  message: string;
  commands: string;
}

export interface CommandRecord {
  id: number;
  ts: string;
  adapter: string;
  cmdline: string;
  exit_code: number | null;
  timed_out: boolean;
  duration_ms: number;
  stdout: string;
  stderr: string;
}

export const api = {
  checkAll: () => invoke<AdapterReport[]>("check_all"),
  upgrade: (items: Outdated[], kind: "selected" | "safe", dryRun: boolean, ignoreRunning = false) =>
    invoke<OpResult[]>("upgrade", { items, kind, dryRun, ignoreRunning }),
  scanProjects: () => invoke<ProjectReport[]>("scan_projects"),
  inventory: (days: number) => invoke<Inventory>("inventory", { days }),
  versionHints: (apps: [string, string, string][]) => invoke<VersionHint[]>("version_hints", { apps }),
  softwareSearch: (query: SoftwareQuery) => invoke<Register>("software_search", { query }),
  softwareRecord: () => invoke<RecordSummary>("software_record"),
  softwareCsv: (query: SoftwareQuery) => invoke<string>("software_csv", { query }),
  unusedApps: (days: number) => invoke<UnusedReport>("unused_apps", { days }),
  rollbackableOps: (limit: number) => invoke<number[]>("rollbackable_ops", { limit }),
  rollback: (opId: number, dryRun: boolean) => invoke<OpResult>("rollback", { opId, dryRun }),
  checkAppUpdate: () => invoke<AppUpdateInfo | null>("check_app_update"),
  installAppUpdate: () => invoke<void>("install_app_update"),
  getConfig: () => invoke<Config>("get_config"),
  setConfig: (config: Config) => invoke<void>("set_config", { config }),
  operations: (limit: number) => invoke<OperationRecord[]>("operations", { limit }),
  commandLog: (limit: number) => invoke<CommandRecord[]>("command_log", { limit }),
  operationsCsv: (limit: number) => invoke<string>("operations_csv", { limit }),
};
