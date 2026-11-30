//! PowerShell modules from the PowerShell Gallery, via Windows PowerShell 5.1
//! (PowerShellGet). Module names and versions are validated before they are placed
//! into a script, so a forged id cannot inject code.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::{classify, is_newer};
use anyhow::{Context, Result};
use serde::Deserialize;

pub struct PsGallery;
const ID: &str = "psgallery";

const LIST_SCRIPT: &str = "Get-InstalledModule -ErrorAction SilentlyContinue | ForEach-Object { \
[pscustomobject]@{n=$_.Name; v=[string]$_.Version; s=$(if($_.InstalledLocation -like \"$env:ProgramFiles*\"){'AllUsers'}else{'CurrentUser'})} } \
| ConvertTo-Json -Compress";

#[derive(Deserialize, Debug)]
struct Item {
    n: String,
    v: String,
    #[serde(default)]
    s: String,
}

fn safe(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// ConvertTo-Json yields an object for a single element and nothing for none.
fn parse_items(json: &str) -> Result<Vec<Item>> {
    let t = json.trim();
    if t.is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str::<Vec<Item>>(t)
        .or_else(|_| serde_json::from_str::<Item>(t).map(|i| vec![i]))
        .context("PowerShellGet: invalid JSON")
}

pub fn parse_installed(json: &str) -> Result<Vec<Package>> {
    Ok(parse_items(json)?
        .into_iter()
        .map(|i| Package { adapter: ID.into(), id: i.n.clone(), name: i.n, version: i.v, source: Some("PSGallery".into()) })
        .collect())
}

/// Combines installed modules with the latest stable versions from the gallery.
pub fn outdated(installed_json: &str, latest_json: &str) -> Result<Vec<Outdated>> {
    let inst = parse_items(installed_json)?;
    let latest = parse_items(latest_json)?;
    let mut out = vec![];
    for i in inst {
        if let Some(l) = latest.iter().find(|l| l.n.eq_ignore_ascii_case(&i.n)) {
            if is_newer(&i.v, &l.v) {
                out.push(Outdated {
                    adapter: ID.into(),
                    id: i.n.clone(),
                    name: i.n,
                    change: classify(&i.v, &l.v),
                    current: i.v,
                    available: l.v.clone(),
                    source: Some("PSGallery".into()),
                    kind: Some(if i.s.is_empty() { "CurrentUser".into() } else { i.s }),
                    informational: false,
                });
            }
        }
    }
    Ok(out)
}

fn ps(script: &str) -> CommandSpec {
    CommandSpec::new(ID, "powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script])
}

impl PackageAdapter for PsGallery {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "PowerShell modules" }
    fn supported_on_this_os(&self) -> bool { cfg!(windows) }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        // PowerShellGet must actually load (old 1.0.0.1 builds on some machines cannot):
        // then the adapter is greyed out instead of reporting a failure.
        self.supported_on_this_os()
            && r.exists("powershell.exe")
            && r.run(&ps("Import-Module PowerShellGet -ErrorAction Stop; Get-Command Get-InstalledModule -ErrorAction Stop | Out-Null")).success()
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, ps(LIST_SCRIPT))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let installed = run_ok(r, ps(LIST_SCRIPT))?;
        let names: Vec<String> = parse_items(&installed)?.into_iter().map(|i| i.n).filter(|n| safe(n)).collect();
        if names.is_empty() {
            return Ok(vec![]);
        }
        let quoted: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
        let script = format!(
            "Find-Module -Name {} -ErrorAction SilentlyContinue | ForEach-Object {{ [pscustomobject]@{{n=$_.Name; v=[string]$_.Version}} }} | ConvertTo-Json -Compress",
            quoted.join(",")
        );
        let latest = run_ok(r, ps(&script).with_timeout(std::time::Duration::from_secs(300)))?;
        outdated(&installed, &latest)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        if !safe(&p.id) || !safe(&p.available) {
            return vec![ps("throw 'refused: unsafe module name or version'")];
        }
        // -Force only suppresses the untrusted-repository prompt (PSGallery is untrusted by
        // default); signature and hash validation of PowerShellGet stay on.
        vec![ps(&format!("Update-Module -Name '{}' -RequiredVersion '{}' -Force -ErrorAction Stop", p.id, p.available))
            .with_timeout(UPGRADE_TIMEOUT)]
    }

    fn requires_elevation(&self, p: &Outdated) -> bool {
        p.kind.as_deref() == Some("AllUsers")
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, ps(LIST_SCRIPT))
    }
    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        if !safe(id) || !safe(version) {
            return None;
        }
        Some(vec![ps(&format!("Install-Module -Name '{id}' -RequiredVersion '{version}' -Force -AllowClobber -ErrorAction Stop"))
            .with_timeout(UPGRADE_TIMEOUT)])
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
