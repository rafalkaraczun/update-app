//! Parser for the text tables printed by PowerShell (`Format-Table`) and the .NET CLI.
//! Header names are localizable, so only positions are used.
//!  - PowerShell style: the dash line is split into groups, one per column.
//!  - .NET style: one unbroken dash line; columns start where the header words start
//!    (separated by 2+ spaces).

fn clean(l: &str) -> &str {
    l.rsplit('\r').next().unwrap_or(l)
}

fn is_dash_line(l: &str) -> bool {
    let t = l.trim();
    t.chars().filter(|c| *c == '-').count() >= 5 && t.chars().all(|c| c == '-' || c == ' ')
}

fn starts_from_groups(line: &[char]) -> Vec<usize> {
    (0..line.len()).filter(|&i| line[i] == '-' && (i == 0 || line[i - 1] == ' ')).collect()
}

fn starts_from_header(h: &[char]) -> Vec<usize> {
    (0..h.len())
        .filter(|&i| {
            !h[i].is_whitespace() && (i == 0 || (h[i - 1].is_whitespace() && (i < 2 || h[i - 2].is_whitespace())))
        })
        .collect()
}

/// Returns data rows as trimmed cells. Stops at the first blank line after the table.
pub fn parse_columns(stdout: &str) -> Vec<Vec<String>> {
    let lines: Vec<&str> = stdout.lines().map(clean).collect();
    let Some(sep) = lines.iter().position(|l| is_dash_line(l)) else { return vec![] };
    if sep == 0 {
        return vec![];
    }
    let sep_chars: Vec<char> = lines[sep].trim_end().chars().collect();
    let starts = if lines[sep].trim().contains(' ') {
        starts_from_groups(&sep_chars)
    } else {
        starts_from_header(&lines[sep - 1].chars().collect::<Vec<_>>())
    };
    if starts.is_empty() {
        return vec![];
    }
    let mut rows = vec![];
    for l in &lines[sep + 1..] {
        if l.trim().is_empty() {
            break;
        }
        let chars: Vec<char> = l.chars().collect();
        rows.push(
            (0..starts.len())
                .map(|i| {
                    let from = starts[i].min(chars.len());
                    let to = starts.get(i + 1).copied().unwrap_or(chars.len()).min(chars.len());
                    chars[from..to.max(from)].iter().collect::<String>().trim().to_string()
                })
                .collect(),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_groups() {
        let s = "Name   Installed Version Latest Version Missing Dependencies Info\n\
                 ----   ----------------- -------------- -------------------- ----\n\
                 7zip   23.01             24.05\n\
                 git    2.40.0            2.45.1                              Held package\n";
        let r = parse_columns(s);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0][0].as_str(), r[0][1].as_str(), r[0][2].as_str()), ("7zip", "23.01", "24.05"));
        assert_eq!(r[1][4], "Held package");
    }

    #[test]
    fn dotnet_unbroken_dashes() {
        let s = "Package Id      Version      Commands\n\
                 -------------------------------------\n\
                 dotnet-ef       8.0.0        dotnet-ef\n";
        let r = parse_columns(s);
        assert_eq!(r[0], vec!["dotnet-ef", "8.0.0", "dotnet-ef"]);
    }

    #[test]
    fn no_table() {
        assert!(parse_columns("Scoop is up to date.\n").is_empty());
    }
}
